//! The media owner: one thread, bounded shared decoders, event-driven
//! presentation. No software decode and no CPU readback in the normal path.

use crate::capability;
use crate::d3d::{
    AdapterDomain, VideoFormat, VideoPresenter, DXGI_ERROR_WAS_STILL_DRAWING_HR,
    DXGI_STATUS_OCCLUDED_HR,
};
use litewall_core::adapter_domains::{AdapterDomains, Lease};
use litewall_core::config::Config;
use litewall_core::coverage::Certificate;
use litewall_core::policy::{self, Generations};
use litewall_core::presenters::{
    OutputIdentity, OutputRecord, PresenterDispatcher, PresenterIdentity,
};
use litewall_core::producer::{
    AssetRevision, DecodeProfile, FrameRef, ProducerCompatibility, ProducerFanout, ProducerToken,
};
use litewall_core::settings::PlaybackSettings;
use litewall_core::trace::{OwnerKind, OwnerTrace};
use litewall_core::traits::ResourceIdentity;
use litewall_core::{Error, Json, Result};
use litewall_win::error::{check_hr, hr, require};
use litewall_win::handles::{Event, OwnedHandle};
use litewall_win::qos::{QosMode, ThreadQos};
use litewall_win::strings::to_wide;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering};

/// Ticks (100 ns) at which the last hot swap completed, for the first transition frame log.
static SWAP_DONE_TICKS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
/// Readers we had to leave owned by Media Foundation after a flush timeout.
static QUARANTINED_READERS: AtomicU64 = AtomicU64::new(0);
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows::core::{implement, Interface, HRESULT};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, OPEN_EXISTING,
};
use windows::Win32::System::Com::StructuredStorage::{
    PropVariantClear, PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::SystemServices::MAXIMUM_WAIT_OBJECTS;
use windows::Win32::System::Threading::{
    CancelWaitableTimer, CreateWaitableTimerExW, GetCurrentThreadId, SetWaitableTimer,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::System::Variant::VT_I8;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const VIDEO_READY_MESSAGE: u32 = WM_APP + 5;
pub const VIDEO_FAILED_MESSAGE: u32 = WM_APP + 6;
pub const VIDEO_RETIRED_MESSAGE: u32 = WM_APP + 9;
pub const VIDEO_WAITING_MESSAGE: u32 = WM_APP + 10;

pub(crate) const READ_TIMEOUT_TICKS: i64 = 30_000_000;
pub(crate) const OCCLUSION_PROBE_TICKS: i64 = 5_000_000;
pub(crate) const RETIREMENT_TICKS: i64 = 30_000_000;
pub(crate) const CREATE_WAITABLE_TIMER_HIGH_RESOLUTION: u32 = 0x0000_0002;
pub(crate) const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

pub(crate) fn now_ticks() -> i64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as i64 / 100
}

#[derive(Debug, Clone)]
pub struct Counters {
    pub demand: Arc<AtomicU64>,
    pub presents: Arc<AtomicU64>,
    pub decoded: Arc<AtomicU64>,
    pub stale: Arc<AtomicU64>,
    pub late: Arc<AtomicU64>,
    pub reads: Arc<AtomicU64>,
    pub loops: Arc<AtomicU64>,
    pub read_pending: Arc<AtomicBool>,
    pub frame_timer: Arc<AtomicBool>,
    pub due: Arc<AtomicBool>,
    pub active: Arc<AtomicBool>,
    pub presentation_waiting: Arc<AtomicBool>,
    pub last_read_us: Arc<AtomicI64>,
    pub last_present_us: Arc<AtomicI64>,
    pub minimum_present_interval_us: Arc<AtomicI64>,
    pub loop_seam_min_us: Arc<AtomicI64>,
    pub loop_seam_max_us: Arc<AtomicI64>,
    pub loop_seams: Arc<AtomicU64>,
    pub loop_underruns: Arc<AtomicU64>,
}

impl Default for Counters {
    fn default() -> Self {
        Self {
            demand: Arc::new(AtomicU64::new(0)),
            presents: Arc::new(AtomicU64::new(0)),
            decoded: Arc::new(AtomicU64::new(0)),
            stale: Arc::new(AtomicU64::new(0)),
            late: Arc::new(AtomicU64::new(0)),
            reads: Arc::new(AtomicU64::new(0)),
            loops: Arc::new(AtomicU64::new(0)),
            read_pending: Arc::new(AtomicBool::new(false)),
            frame_timer: Arc::new(AtomicBool::new(false)),
            due: Arc::new(AtomicBool::new(false)),
            active: Arc::new(AtomicBool::new(false)),
            presentation_waiting: Arc::new(AtomicBool::new(false)),
            last_read_us: Arc::new(AtomicI64::new(0)),
            last_present_us: Arc::new(AtomicI64::new(0)),
            minimum_present_interval_us: Arc::new(AtomicI64::new(i64::MAX)),
            loop_seam_min_us: Arc::new(AtomicI64::new(i64::MAX)),
            loop_seam_max_us: Arc::new(AtomicI64::new(0)),
            loop_seams: Arc::new(AtomicU64::new(0)),
            loop_underruns: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl Counters {
    pub fn json(&self) -> Json {
        let mut value = Json::object();
        value
            .set("frame_demand", self.demand.load(Ordering::Relaxed) as f64)
            .set("presents", self.presents.load(Ordering::Relaxed) as f64)
            .set(
                "decoded_samples",
                self.decoded.load(Ordering::Relaxed) as f64,
            )
            .set("dropped_stale", self.stale.load(Ordering::Relaxed) as f64)
            .set("late_frames", self.late.load(Ordering::Relaxed) as f64)
            .set("decode_requests", self.reads.load(Ordering::Relaxed) as f64)
            .set("loops", self.loops.load(Ordering::Relaxed) as f64)
            .set("read_pending", self.read_pending.load(Ordering::Relaxed))
            .set(
                "frame_timer_armed",
                self.frame_timer.load(Ordering::Relaxed),
            )
            .set("due_content", self.due.load(Ordering::Relaxed))
            .set("active", self.active.load(Ordering::Relaxed))
            .set(
                "presentation_waiting",
                self.presentation_waiting.load(Ordering::Relaxed),
            )
            .set(
                "last_read_us",
                self.last_read_us.load(Ordering::Relaxed) as f64,
            )
            .set(
                "last_present_us",
                self.last_present_us.load(Ordering::Relaxed) as f64,
            );
        let minimum = self.minimum_present_interval_us.load(Ordering::Relaxed);
        value.set(
            "minimum_present_interval_us",
            if minimum == i64::MAX {
                Json::Null
            } else {
                Json::Number(minimum as f64)
            },
        );
        let seams = self.loop_seams.load(Ordering::Relaxed);
        value
            .set(
                "loop_seam_min_us",
                if seams == 0 {
                    Json::Null
                } else {
                    Json::Number(self.loop_seam_min_us.load(Ordering::Relaxed) as f64)
                },
            )
            .set(
                "loop_seam_max_us",
                if seams == 0 {
                    Json::Null
                } else {
                    Json::Number(self.loop_seam_max_us.load(Ordering::Relaxed) as f64)
                },
            )
            .set("loop_seams", seams as f64)
            .set(
                "loop_underruns",
                self.loop_underruns.load(Ordering::Relaxed) as f64,
            )
            .set("application_cpu_readbacks", 0)
            .set("application_copy_resource_calls", 0);
        value
    }
}

pub struct Binding {
    pub window: windows::Win32::Foundation::HWND,
    pub output: Arc<OutputRecord>,
    pub fit: String,
    pub expected_adapter: u64,
    pub assignment: Config,
    pub effective_rate: i32,
}

impl Clone for Binding {
    fn clone(&self) -> Self {
        Self {
            window: self.window,
            output: self.output.clone(),
            fit: self.fit.clone(),
            expected_adapter: self.expected_adapter,
            assignment: self.assignment.clone(),
            effective_rate: self.effective_rate,
        }
    }
}

pub(crate) struct BindingControl {
    pub(crate) binding: Binding,
    pub(crate) alive: AtomicBool,
    pub(crate) remove: AtomicBool,
    pub(crate) installed: AtomicBool,
    pub(crate) retired: AtomicBool,
    pub(crate) retirement_notified: AtomicBool,
}

// `Binding` is immutable after publication and the mutable flags are atomics;
// the window handle is only used from the owner thread or for posting.
unsafe impl Send for BindingControl {}
unsafe impl Sync for BindingControl {}

#[derive(Clone)]
pub(crate) enum SamplePayload {
    Media(IMFSample),
    Bgra {
        pixels: Arc<Vec<u8>>,
        width: u32,
        height: u32,
    },
}

// Media Foundation samples and immutable decoded BGRA Arc buffers are thread-safe
// payloads handed across the bounded fanout without mutation.
unsafe impl Send for SamplePayload {}
unsafe impl Sync for SamplePayload {}

#[derive(Clone, Copy)]
pub(crate) struct SendHwnd(windows::Win32::Foundation::HWND);

// HWND is process-wide and thread-agnostic for posting. No Rust reference or
// borrowed object is carried across the thread boundary.
unsafe impl Send for SendHwnd {}
unsafe impl Sync for SendHwnd {}

pub(crate) struct CallbackState {
    result: Option<ReadResult>,
    request: ProducerToken,
    closing: bool,
}

pub(crate) struct ReadResult {
    pub(crate) status: HRESULT,
    pub(crate) flags: u32,
    pub(crate) pts: i64,
    pub(crate) sample: Option<SamplePayload>,
    pub(crate) token: ProducerToken,
}

pub(crate) struct CallbackShared {
    pub(crate) state: Mutex<CallbackState>,
    pub(crate) available: Event,
    /// Stays set: the owner's wait wakes on it, and the check that closes the reader comes after.
    pub(crate) flushed: Event,
}

impl CallbackShared {
    fn new() -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            state: Mutex::new(CallbackState {
                result: None,
                request: ProducerToken::default(),
                closing: false,
            }),
            available: Event::new(false, false)?,
            flushed: Event::new(true, false)?,
        }))
    }

    fn request(&self, token: ProducerToken) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.result.is_some() || state.closing {
            return false;
        }
        state.request = token;
        true
    }

    fn take(&self) -> Option<ReadResult> {
        self.state.lock().unwrap().result.take()
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closing = true;
        state.result = None;
    }
}

#[implement(IMFSourceReaderCallback)]
pub(crate) struct ReaderCallback {
    shared: Arc<CallbackShared>,
}

impl IMFSourceReaderCallback_Impl for ReaderCallback_Impl {
    fn OnReadSample(
        &self,
        hrstatus: HRESULT,
        _dwstreamindex: u32,
        dwstreamflags: u32,
        lltimestamp: i64,
        psample: windows::core::Ref<IMFSample>,
    ) -> windows::core::Result<()> {
        let mut state = self.shared.state.lock().unwrap();
        if state.closing {
            return Ok(());
        }
        if state.result.is_some() {
            return Err(windows::core::Error::from_hresult(HRESULT(
                0x8000_FFFFu32 as i32,
            )));
        }
        state.result = Some(ReadResult {
            status: hrstatus,
            flags: dwstreamflags,
            pts: lltimestamp,
            sample: psample
                .as_ref()
                .map(|sample| SamplePayload::Media(sample.clone())),
            token: state.request,
        });
        drop(state);
        self.shared.available.set();
        Ok(())
    }

    fn OnFlush(&self, _dwstreamindex: u32) -> windows::core::Result<()> {
        self.shared.flushed.set();
        Ok(())
    }

    fn OnEvent(
        &self,
        _dwstreamindex: u32,
        _pevent: windows::core::Ref<IMFMediaEvent>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

pub(crate) struct Reader {
    pub(crate) reader: Option<IMFSourceReader>,
    pub(crate) callback_interface: Option<IMFSourceReaderCallback>,
    pub(crate) callback: Option<Arc<CallbackShared>>,
    pub(crate) pending: bool,
    pub(crate) flushing: bool,
    pub(crate) closed: bool,
}

impl Reader {
    fn new() -> Self {
        Self {
            reader: None,
            callback_interface: None,
            callback: None,
            pending: false,
            flushing: false,
            closed: false,
        }
    }

    fn begin_close(&mut self) -> Result<()> {
        if self.closed || self.flushing {
            return Ok(());
        }
        if let Some(callback) = &self.callback {
            callback.close();
        }
        if let (Some(reader), true) = (&self.reader, self.pending) {
            if let Some(callback) = &self.callback {
                callback.flushed.reset();
            }
            hr(
                unsafe { reader.Flush(MF_SOURCE_READER_ALL_STREAMS.0 as u32) },
                "reader flush",
            )?;
            self.flushing = true;
            return Ok(());
        }
        self.finish_close();
        Ok(())
    }

    fn finish_close(&mut self) {
        self.pending = false;
        self.flushing = false;
        self.reader = None;
        self.callback_interface = None;
        self.callback = None;
        self.closed = true;
    }

    /// Leave a reader with a read or flush in flight owned by Media Foundation.
    /// Dropping the COM references here would pull the source reader out from
    /// under an async read (and, on the thread pool's timer, fail-fast the
    /// process); one leaked reader is cheaper than that.
    fn quarantine(&mut self) {
        if self.closed {
            return;
        }
        if let Some(callback) = self.callback.take() {
            callback.close();
        }
        if let Some(reader) = self.reader.take() {
            std::mem::forget(reader);
        }
        if let Some(callback) = self.callback_interface.take() {
            std::mem::forget(callback);
        }
        self.pending = false;
        self.flushing = false;
        self.closed = true;
        QUARANTINED_READERS.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        if let Some(callback) = &self.callback {
            callback.close();
        }
        let mut safe = !self.pending && !self.flushing;
        if let (Some(reader), true) = (&self.reader, self.pending) {
            let requested = if self.flushing {
                true
            } else {
                if let Some(callback) = &self.callback {
                    callback.flushed.reset();
                }
                unsafe { reader.Flush(MF_SOURCE_READER_ALL_STREAMS.0 as u32) }.is_ok()
            };
            if requested {
                if let Some(callback) = &self.callback {
                    safe = unsafe { WaitForSingleObject(callback.flushed.get(), 1500) }
                        == WAIT_OBJECT_0;
                }
            }
        }
        if safe {
            self.reader = None;
            self.callback_interface = None;
            self.callback = None;
        } else {
            self.quarantine();
        }
    }
}

pub(crate) enum DomainMedia {
    Video,
    Gif {
        frames: Vec<Arc<Vec<u8>>>,
        delays_100ns: Vec<i64>,
        index: usize,
        pts_cursor: i64,
        loop_index: usize,
    },
    Image {
        pixels: Option<Arc<Vec<u8>>>,
        width: u32,
        height: u32,
        sent: bool,
    },
}

pub(crate) struct ProducerState {
    pub(crate) id: u64,
    pub(crate) asset_file: Option<OwnedHandle>,
    pub(crate) source: Reader,
    pub(crate) timeline: policy::Timeline,
    pub(crate) epoch: u64,
    pub(crate) assignment_epoch: u64,
    pub(crate) generations: Generations,
    pub(crate) format: VideoFormat,
    pub(crate) media: DomainMedia,
    pub(crate) eos: bool,
    pub(crate) trimmed: bool,
    pub(crate) empty_reads: u32,
    pub(crate) corrupt_reads: u32,
    pub(crate) resolved_width: u32,
    pub(crate) resolved_height: u32,
    pub(crate) decoder_array_size: u32,
    pub(crate) pending_since: i64,
}

pub(crate) struct DomainState {
    pub(crate) lease: Lease,
    pub(crate) native: Option<Arc<AdapterDomain>>,
    pub(crate) assignment: Config,
    pub(crate) effective_rate: i32,
    pub(crate) producer: ProducerState,
    pub(crate) fanout: Option<ProducerFanout<SamplePayload>>,
    pub(crate) running: bool,
    pub(crate) retiring: bool,
    pub(crate) closed: bool,
    pub(crate) quarantined: bool,
    pub(crate) removed: bool,
    pub(crate) retirement_end: i64,
    pub(crate) failure: String,
    pub(crate) closed_reads: u64,
    pub(crate) closed_decoded: u64,
    pub(crate) closed_high_water: usize,
    pub(crate) sw_fallback_attempted: bool,
    pub(crate) post_warmup_trimmed: bool,
}

pub(crate) struct PresenterRecord {
    pub(crate) control: Arc<BindingControl>,
    pub(crate) domain: usize,
    pub(crate) output: Arc<OutputRecord>,
    pub(crate) identity: PresenterIdentity,
    pub(crate) native: Option<VideoPresenter>,
    pub(crate) current: Option<FrameRef<SamplePayload>>,
    pub(crate) gpu_key: Option<PresenterIdentity>,
    pub(crate) complete: Option<windows::Win32::Graphics::Direct3D11::ID3D11Query>,
    pub(crate) demand: policy::Demand,
    pub(crate) previously_active: bool,
    pub(crate) first: bool,
    pub(crate) first_after_loop: bool,
    pub(crate) rendered: bool,
    pub(crate) previous_present_us: i64,
    pub(crate) last_submit_ticks: i64,
    pub(crate) next_cap_due_ticks: i64,
    pub(crate) last_occlusion_probe: i64,
    pub(crate) submitted_at: i64,
    pub(crate) presents: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) fit: String,
    pub(crate) transition_last_sample: Option<SamplePayload>,
    pub(crate) transition_complete: Option<windows::Win32::Graphics::Direct3D11::ID3D11Query>,
    pub(crate) transition_next_tick: i64,
    /// Outgoing domain held alive for the reveal (item 1): while a transition
    /// runs, the old producer keeps decoding and its latest frame is blitted into the
    /// presenter's prev texture each transition tick, so the unrevealed side keeps
    /// playing. Released (detach + begin_empty retire) when the transition finishes.
    pub(crate) transition_old_domain: Option<usize>,
    pub(crate) transition_old_identity: Option<PresenterIdentity>,
    pub(crate) transition_old_format: Option<VideoFormat>,
    pub(crate) transition_old_seq: u64,
    pub(crate) traced_revision: u64,
    pub(crate) retired: bool,
    pub(crate) preunlock_priming: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveDirective {
    pub render_scale_pct: u32,
    pub max_swapchain_size: (u32, u32),
    pub adaptive_fps_cap: u32,
    pub allow_crossfade: bool,
    pub media_eco_qos: bool,
    pub boot_boost: bool,
    /// Battery/conserving fps cap (0 = ambient). Interactive with
    /// adaptive: lowest non-zero wins in the present layer.
    pub battery_fps_cap: u32,
    /// Decoded frames kept ready per output (producer surface budget).
    pub buffered_frames: u32,
}

impl Default for AdaptiveDirective {
    fn default() -> Self {
        Self {
            render_scale_pct: 100,
            max_swapchain_size: (0, 0),
            adaptive_fps_cap: 0,
            allow_crossfade: true,
            media_eco_qos: false,
            boot_boost: false,
            battery_fps_cap: 0,
            buffered_frames: 4,
        }
    }
}

pub struct MediaSwapRequest {
    pub output: OutputIdentity,
    pub assignment: Config,
    pub fit: String,
    pub effective_rate: i32,
    pub transition_ms: u32,
    /// circle reveal instead of the built-in crossfade for this swap
    pub transition_circle: bool,
    pub preloaded: Option<crate::preloader::PreloadedAsset>,
}

pub(crate) struct MediaShared {
    pub(crate) control: SendHwnd,
    pub(crate) config: Config,
    pub(crate) changed: Event,
    pub(crate) ack: Event,
    pub(crate) snapshot_done: Event,
    pub(crate) owner_done: Event,
    pub(crate) stop: AtomicBool,
    pub(crate) snapshot_requested: AtomicBool,
    pub(crate) finished: AtomicBool,
    pub(crate) native_refresh_requested: AtomicBool,
    pub(crate) trim_requested: AtomicBool,
    pub(crate) presentation_blocked_hint: AtomicBool,
    pub(crate) device_invalidation_requested: AtomicBool,
    pub(crate) fullscreen_active: AtomicBool,
    pub(crate) audio_muted_effective: AtomicBool,
    /// Shared spectrum snapshot cell (frame-rust port): the owner thread's
    /// `AudioController` publishes here; `VideoSession::audio_spectrum` reads.
    pub(crate) spectrum: Arc<Mutex<crate::fft::AudioSpectrumSnapshot>>,
    pub(crate) ignore_dxgi_occlusion: AtomicBool,
    pub(crate) force_software_decode: AtomicBool,
    pub(crate) settings_dirty: AtomicBool,
    pub(crate) live_dirty: AtomicBool,
    pub(crate) swap_dirty: AtomicBool,
    pub(crate) adaptive_dirty: AtomicBool,
    pub(crate) adaptive: Mutex<AdaptiveDirective>,
    pub(crate) detected_tier: AtomicU8,
    pub(crate) sw_decode_active: AtomicBool,
    pub(crate) bindings: Mutex<Vec<Arc<BindingControl>>>,
    pub(crate) last_outputs: Mutex<HashMap<u64, OutputIdentity>>,
    pub(crate) settings: Mutex<SettingsRequest>,
    pub(crate) fit_updates: Mutex<Vec<(Option<OutputIdentity>, String)>>,
    pub(crate) span_crops: Mutex<Vec<(OutputIdentity, Option<windows::Win32::Foundation::RECT>)>>,
    pub(crate) resizes: Mutex<Vec<(OutputIdentity, u32, u32)>>,
    pub(crate) swap_requests: Mutex<Vec<MediaSwapRequest>>,
    pub(crate) swap_done: Event,
    pub(crate) swap_result: Mutex<Result<()>>,
    pub(crate) info: Mutex<Json>,
    pub(crate) error: Mutex<String>,
    pub(crate) output_errors: Mutex<HashMap<u64, (OutputIdentity, String)>>,
    pub(crate) device_error: AtomicBool,
    pub(crate) counters: Counters,
    pub(crate) publications: OwnerTrace,
    pub(crate) trace: OwnerTrace,
    pub(crate) owner_tid: AtomicU64,
    pub(crate) gate_acks: AtomicU64,
    pub(crate) admissions: AtomicU64,
    pub(crate) timer_arms: AtomicU64,
    pub(crate) timer_disarms: AtomicU64,
    pub(crate) first_output: Arc<OutputRecord>,
}

pub(crate) struct SettingsRequest {
    common: PlaybackSettings,
    rate: i32,
    changed: bool,
    outputs: Vec<OutputSettings>,
}

#[derive(Clone)]
pub(crate) struct OutputSettings {
    output: OutputIdentity,
    settings: PlaybackSettings,
    rate: i32,
}

impl MediaShared {
    pub(crate) fn bindings(&self) -> Vec<Arc<BindingControl>> {
        self.bindings.lock().unwrap().clone()
    }

    pub(crate) fn post(&self, message: u32, output: &OutputRecord) {
        let _ = unsafe {
            PostMessageW(
                Some(self.control.0),
                message,
                WPARAM(output.generations.host as usize),
                LPARAM(output.topology_generation as isize),
            )
        };
    }
}

pub struct VideoSession {
    shared: Arc<MediaShared>,
    owner: Option<JoinHandle<()>>,
}

pub(crate) struct MediaApartment {
    pub(crate) initialized: bool,
}

impl MediaApartment {
    fn new() -> Result<Self> {
        let status = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            )
        };
        if status.is_err() && status != HRESULT(0x8001_0106u32 as i32) {
            return Err(Error::new(format!("media COM HRESULT={}", status.0 as u32)));
        }
        if let Err(error) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) } {
            if status.is_ok() {
                unsafe {
                    windows::Win32::System::Com::CoUninitialize();
                }
            }
            return Err(Error::new(format!(
                "MF startup HRESULT={}",
                error.code().0 as u32
            )));
        }
        Ok(Self {
            initialized: status.is_ok(),
        })
    }
}

impl Drop for MediaApartment {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            if self.initialized {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

impl VideoSession {
    pub fn new(
        control: windows::Win32::Foundation::HWND,
        config: Config,
        bindings: Vec<Binding>,
    ) -> Result<Self> {
        if bindings.is_empty() || bindings.len() > 8 {
            return Err(Error::new("qualified output budget"));
        }
        let changed = Event::new(false, false)?;
        let ack = Event::new(false, false)?;
        let snapshot_done = Event::new(false, false)?;
        let swap_done = Event::new(true, false)?;
        let owner_done = Event::new(true, false)?;
        let mut controls: Vec<Arc<BindingControl>> = Vec::new();
        let mut last_outputs = HashMap::new();
        for binding in bindings {
            if binding.window.0.is_null()
                || binding.output.generations.graphics == 0
                || binding.output.generations.media == 0
            {
                return Err(Error::new("valid output device/playback generation"));
            }
            if controls
                .iter()
                .any(|prior| prior.binding.output.identity.id == binding.output.identity.id)
            {
                return Err(Error::new("unique output"));
            }
            last_outputs.insert(binding.output.identity.id, binding.output.identity);
            controls.push(Arc::new(BindingControl {
                binding,
                alive: AtomicBool::new(true),
                remove: AtomicBool::new(false),
                installed: AtomicBool::new(false),
                retired: AtomicBool::new(false),
                retirement_notified: AtomicBool::new(false),
            }));
        }
        let first_output = controls[0].binding.output.clone();
        let first_rate = controls[0].binding.assignment.settings.rate_milli;
        let shared = Arc::new(MediaShared {
            control: SendHwnd(control),
            config: config.clone(),
            changed,
            ack,
            snapshot_done,
            owner_done,
            stop: AtomicBool::new(false),
            snapshot_requested: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            native_refresh_requested: AtomicBool::new(false),
            trim_requested: AtomicBool::new(false),
            presentation_blocked_hint: AtomicBool::new(false),
            device_invalidation_requested: AtomicBool::new(false),
            fullscreen_active: AtomicBool::new(false),
            audio_muted_effective: AtomicBool::new(config.settings.audio.muted),
            spectrum: Arc::new(Mutex::new(crate::fft::AudioSpectrumSnapshot::SILENT)),
            ignore_dxgi_occlusion: AtomicBool::new(false),
            force_software_decode: AtomicBool::new(false),
            settings_dirty: AtomicBool::new(false),
            live_dirty: AtomicBool::new(false),
            swap_dirty: AtomicBool::new(false),
            adaptive_dirty: AtomicBool::new(false),
            adaptive: Mutex::new(AdaptiveDirective::default()),
            detected_tier: AtomicU8::new(0),
            sw_decode_active: AtomicBool::new(false),
            bindings: Mutex::new(controls),
            last_outputs: Mutex::new(last_outputs),
            settings: Mutex::new(SettingsRequest {
                common: config.settings.clone(),
                rate: first_rate,
                changed: false,
                outputs: Vec::new(),
            }),
            fit_updates: Mutex::new(Vec::new()),
            span_crops: Mutex::new(Vec::new()),
            resizes: Mutex::new(Vec::new()),
            swap_requests: Mutex::new(Vec::new()),
            swap_done,
            swap_result: Mutex::new(Ok(())),
            info: Mutex::new(Json::object()),
            error: Mutex::new(String::new()),
            output_errors: Mutex::new(HashMap::new()),
            device_error: AtomicBool::new(false),
            counters: Counters::default(),
            publications: OwnerTrace::new(),
            trace: OwnerTrace::new(),
            owner_tid: AtomicU64::new(0),
            gate_acks: AtomicU64::new(0),
            admissions: AtomicU64::new(0),
            timer_arms: AtomicU64::new(0),
            timer_disarms: AtomicU64::new(0),
            first_output: first_output.clone(),
        });
        let owner_shared = shared.clone();
        let owner = std::thread::Builder::new()
            .name("litewallpaper-media".into())
            .spawn(move || {
                match MediaApartment::new() {
                    Ok(_apartment) => {
                        let mut owner = MediaOwner::new(owner_shared.clone());
                        if let Err(error) = owner.run() {
                            let message = capability::describe(&error);
                            *owner_shared.error.lock().unwrap() = message.clone();
                            owner_shared
                                .info
                                .lock()
                                .unwrap()
                                .set("error", message.clone());
                            let controls = owner_shared.bindings();
                            let mut errors = owner_shared.output_errors.lock().unwrap();
                            for control in &controls {
                                control.binding.output.admission.close();
                                errors.insert(
                                    control.binding.output.identity.id,
                                    (control.binding.output.identity, message.clone()),
                                );
                            }
                            drop(errors);
                            for control in &controls {
                                owner_shared.post(VIDEO_FAILED_MESSAGE, &control.binding.output);
                            }
                        }
                        owner.finish();
                    }
                    Err(error) => {
                        let message = capability::describe(&error);
                        *owner_shared.error.lock().unwrap() = message.clone();
                        owner_shared
                            .info
                            .lock()
                            .unwrap()
                            .set("error", message.clone());
                        owner_shared.finished.store(true, Ordering::Relaxed);
                        let controls = owner_shared.bindings();
                        let mut errors = owner_shared.output_errors.lock().unwrap();
                        for control in &controls {
                            control.alive.store(false, Ordering::Relaxed);
                            control.retired.store(true, Ordering::Relaxed);
                            control.binding.output.admission.close();
                            errors.insert(
                                control.binding.output.identity.id,
                                (control.binding.output.identity, message.clone()),
                            );
                        }
                        drop(errors);
                        for control in &controls {
                            if !control.retirement_notified.swap(true, Ordering::Relaxed) {
                                owner_shared.post(VIDEO_FAILED_MESSAGE, &control.binding.output);
                            }
                        }
                    }
                }
                owner_shared.owner_done.set();
                owner_shared.ack.set();
                owner_shared.snapshot_done.set();
            })
            .map_err(|error| Error::new(format!("media owner: {error}")))?;
        Ok(Self {
            shared,
            owner: Some(owner),
        })
    }

    pub fn set_output_gates(
        &self,
        output: OutputIdentity,
        gates: u32,
        acknowledge: bool,
    ) -> Result<()> {
        let controls = self.shared.bindings();
        let Some(control) = controls
            .iter()
            .find(|control| control.binding.output.identity == output)
        else {
            return Ok(());
        };
        if !control.alive.load(Ordering::Relaxed) || control.remove.load(Ordering::Relaxed) {
            return Ok(());
        }
        self.shared.ack.reset();
        let record = control.binding.output.admission.mask(gates, None);
        let revision = record.revision;
        self.shared
            .publications
            .record(OwnerKind::Publication, revision, record.gates);
        self.shared.changed.set();
        if acknowledge {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !control.binding.output.admission.acknowledged(revision) {
                if std::time::Instant::now() >= end {
                    return Err(Error::new("owner gate acknowledgment timeout"));
                }
                if self.shared.ack.wait(3000) != WAIT_OBJECT_0 {
                    return Err(Error::new("owner gate acknowledgment timeout"));
                }
            }
        }
        Ok(())
    }

    pub fn issue_output_coverage(
        &self,
        identity: OutputIdentity,
        lease: &Certificate,
    ) -> Result<bool> {
        let controls = self.shared.bindings();
        let Some(control) = controls
            .iter()
            .find(|control| control.binding.output.identity == identity)
        else {
            return Ok(false);
        };
        if !control.alive.load(Ordering::Relaxed) || control.remove.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let output = &control.binding.output;
        if !output.accepts(lease.token) || !output.admission.issue(lease, None) {
            return Ok(false);
        }
        let record = output.admission.read(false, None);
        self.shared
            .publications
            .record(OwnerKind::Publication, record.revision, record.gates);
        self.shared.changed.set();
        Ok(true)
    }

    pub fn renew_output_coverage(
        &self,
        identity: OutputIdentity,
        lease: &Certificate,
        observed: i64,
        token: litewall_core::coverage::Token,
        timing: Option<&mut litewall_core::admission::RenewalTiming>,
    ) -> Result<bool> {
        let controls = self.shared.bindings();
        let Some(control) = controls
            .iter()
            .find(|control| control.binding.output.identity == identity)
        else {
            return Ok(false);
        };
        if !control.alive.load(Ordering::Relaxed) || control.remove.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let output = &control.binding.output;
        if !output.accepts(lease.token)
            || !output.accepts(token)
            || !output.admission.renew(lease, observed, token, None, timing)
        {
            return Ok(false);
        }
        let record = output.admission.read(false, None);
        self.shared
            .publications
            .record(OwnerKind::Publication, record.revision, record.gates);
        self.shared.changed.set();
        Ok(true)
    }

    pub fn remove_output(&self, output: OutputIdentity) -> bool {
        let controls = self.shared.bindings();
        let Some(control) = controls
            .iter()
            .find(|control| control.binding.output.identity == output)
        else {
            return false;
        };
        if !control.alive.load(Ordering::Relaxed) || control.remove.swap(true, Ordering::Relaxed) {
            return false;
        }
        control.binding.output.admission.close();
        self.shared.changed.set();
        true
    }

    pub fn add_output(&self, binding: Binding) -> bool {
        if self.shared.stop.load(Ordering::Relaxed)
            || self.owner.as_ref().is_none_or(JoinHandle::is_finished)
            || binding.window.0.is_null()
            || binding.output.identity.id == 0
            || binding.output.identity.incarnation == 0
            || binding.output.generations.graphics == 0
            || binding.output.generations.media == 0
        {
            return false;
        }
        let mut bindings = self.shared.bindings.lock().unwrap();
        bindings.retain(|control| {
            !(control.retired.load(Ordering::Relaxed)
                && control.retirement_notified.load(Ordering::Relaxed))
        });
        let mut active = 0usize;
        for control in bindings.iter() {
            if control.alive.load(Ordering::Relaxed) && !control.remove.load(Ordering::Relaxed) {
                active += 1;
            }
            if control.binding.output.identity.id == binding.output.identity.id {
                return false;
            }
        }
        if active >= 8 || bindings.len() >= 16 {
            return false;
        }
        let mut last = self.shared.last_outputs.lock().unwrap();
        if let Some(previous) = last.get(&binding.output.identity.id) {
            if binding.output.identity.incarnation <= previous.incarnation {
                return false;
            }
        }
        last.insert(binding.output.identity.id, binding.output.identity);
        drop(last);
        bindings.push(Arc::new(BindingControl {
            binding,
            alive: AtomicBool::new(true),
            remove: AtomicBool::new(false),
            installed: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            retirement_notified: AtomicBool::new(false),
        }));
        drop(bindings);
        self.shared.changed.set();
        true
    }

    pub fn presentation_changed(&self) {
        if !self
            .shared
            .presentation_blocked_hint
            .swap(false, Ordering::AcqRel)
        {
            return;
        }
        let mut changed = false;
        for control in self.shared.bindings() {
            if control.alive.load(Ordering::Relaxed)
                && !control.remove.load(Ordering::Relaxed)
                && control.binding.output.presentation_blocked()
            {
                control.binding.output.set_presentation_blocked(false);
                changed = true;
            }
        }
        if changed {
            self.shared.changed.set();
        }
    }

    pub fn native_state_changed(&self) {
        if !self
            .shared
            .native_refresh_requested
            .swap(true, Ordering::Relaxed)
        {
            self.shared.changed.set();
        }
    }

    pub fn stop(&mut self) {
        let Some(owner) = self.owner.take() else {
            return;
        };
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.changed.set();
        // Wait for the owner to finish its teardown (and MFShutdown) before the
        // caller can clear the host windows the owner still uses.
        let _ = owner.join();
    }

    pub fn set_fit(&self, output: Option<OutputIdentity>, fit: &str) {
        self.shared
            .fit_updates
            .lock()
            .unwrap()
            .push((output, fit.to_string()));
        self.shared.live_dirty.store(true, Ordering::Release);
        self.shared.changed.set();
    }

    pub fn set_span_crops(&self, crops: Vec<(OutputIdentity, Option<windows::Win32::Foundation::RECT>)>) {
        *self.shared.span_crops.lock().unwrap() = crops;
        self.shared.live_dirty.store(true, Ordering::Release);
        self.shared.changed.set();
    }

    pub fn resize_output(&self, output: OutputIdentity, width: u32, height: u32) {
        self.shared
            .resizes
            .lock()
            .unwrap()
            .push((output, width, height));
        self.shared.live_dirty.store(true, Ordering::Release);
        self.shared.changed.set();
    }

    pub fn swap_media(&self, requests: Vec<MediaSwapRequest>) -> Result<()> {
        if requests.is_empty() {
            return Ok(());
        }
        if self.shared.stop.load(Ordering::Relaxed)
            || self.owner.as_ref().is_none_or(JoinHandle::is_finished)
        {
            return Err(Error::new("media session stopped"));
        }
        self.shared.swap_done.reset();
        *self.shared.swap_requests.lock().unwrap() = requests;
        *self.shared.swap_result.lock().unwrap() = Ok(());
        self.shared.swap_dirty.store(true, Ordering::Release);
        self.shared.changed.set();
        if unsafe { WaitForSingleObject(self.shared.swap_done.get(), 4000) } != WAIT_OBJECT_0 {
            return Err(Error::new("media swap timeout"));
        }
        std::mem::replace(&mut *self.shared.swap_result.lock().unwrap(), Ok(()))
    }

    pub fn set_fullscreen_active(&self, fullscreen: bool) {
        if self
            .shared
            .fullscreen_active
            .swap(fullscreen, Ordering::Relaxed)
            != fullscreen
        {
            self.shared.changed.set();
        }
    }

    pub fn audio_muted_effective(&self) -> bool {
        self.shared.audio_muted_effective.load(Ordering::Relaxed)
    }

    /// Latest published stereo spectrum (frame-rust port): `left_64`/`right_64`
    /// bands + peak, silent while muted/paused/no-audio. The snapshot cell is
    /// shared with the owner thread's `AudioController` (single source).
    #[must_use]
    pub fn audio_spectrum(&self) -> crate::fft::AudioSpectrumSnapshot {
        *self.shared.spectrum.lock().unwrap()
    }

    pub fn set_ignore_dxgi_occlusion_for_harness(&self, ignore: bool) {
        self.shared
            .ignore_dxgi_occlusion
            .store(ignore, Ordering::Relaxed);
    }

    pub fn set_force_software_decode_for_harness(&self, enabled: bool) {
        self.shared
            .force_software_decode
            .store(enabled, Ordering::Relaxed);
    }

    pub fn trim_memory(&self) {
        self.shared.trim_requested.store(true, Ordering::Release);
        self.shared.changed.set();
    }

    pub fn snapshot(&self, gpu: bool) -> Json {
        if gpu
            && self
                .owner
                .as_ref()
                .is_some_and(|owner| !owner.is_finished())
        {
            self.shared.snapshot_done.reset();
            self.shared
                .snapshot_requested
                .store(true, Ordering::Relaxed);
            self.shared.changed.set();
            let _ = unsafe { WaitForSingleObject(self.shared.snapshot_done.get(), 2000) };
        }
        let mut value = self.shared.info.lock().unwrap().clone();
        value.set("counters", self.shared.counters.json());
        let records = self.shared.first_output.admission.snapshot();
        let at = litewall_core::now_us();
        value
            .set("requested_gate_revision", records.requested.revision as f64)
            .set("requested_gates", f64::from(records.requested.gates))
            .set(
                "effective_gates",
                f64::from(records.requested.effective(at)),
            )
            .set("applied_gates", f64::from(records.applied.gates))
            .set("applied_gate_revision", records.applied.revision as f64)
            .set(
                "gate_snapshot_consistent",
                records.applied.revision == records.requested.revision
                    && records.applied.lease.serial == records.requested.lease.serial,
            )
            .set("lease_id", records.requested.lease.serial as f64)
            .set("ack_lease_id", records.applied.lease.serial as f64)
            .set(
                "lease_valid_until_us",
                if records.requested.lease.positive {
                    Json::Number(records.requested.lease.expires_at as f64)
                } else {
                    Json::Null
                },
            )
            .set("lease_misses", records.misses as f64)
            .set(
                "owner_tid",
                self.shared.owner_tid.load(Ordering::Relaxed) as f64,
            )
            .set(
                "gate_acks",
                self.shared.gate_acks.load(Ordering::Relaxed) as f64,
            )
            .set(
                "active_admissions",
                self.shared.admissions.load(Ordering::Relaxed) as f64,
            )
            .set(
                "timer_arms",
                self.shared.timer_arms.load(Ordering::Relaxed) as f64,
            )
            .set(
                "timer_disarms",
                self.shared.timer_disarms.load(Ordering::Relaxed) as f64,
            );
        value.set("owner_trace", self.shared.trace.json());
        value.set("publication_trace", self.shared.publications.json());
        value
    }

    pub fn error(&self) -> String {
        self.shared.error.lock().unwrap().clone()
    }

    pub fn output_error(&self, output: OutputIdentity) -> String {
        self.shared
            .output_errors
            .lock()
            .unwrap()
            .get(&output.id)
            .filter(|(identity, _)| *identity == output)
            .map(|(_, message)| message.clone())
            .unwrap_or_default()
    }

    pub fn set_adaptive_directive(&self, directive: AdaptiveDirective) {
        let mut guard = self.shared.adaptive.lock().unwrap();
        if *guard == directive {
            return;
        }
        *guard = directive;
        drop(guard);
        self.shared.adaptive_dirty.store(true, Ordering::Release);
        self.shared.changed.set();
    }

    pub fn detected_hardware_tier(&self) -> Option<litewall_core::adaptive::HardwareTier> {
        litewall_core::adaptive::HardwareTier::from_u8(
            self.shared.detected_tier.load(Ordering::Acquire),
        )
    }

    pub fn governor_metrics(&self) -> (u64, bool) {
        let drops = self.shared.counters.late.load(Ordering::Relaxed)
            + self.shared.counters.stale.load(Ordering::Relaxed);
        let sw = self.shared.sw_decode_active.load(Ordering::Relaxed);
        (drops, sw)
    }

    pub fn settings(&self, settings: &PlaybackSettings, rate: i32) {
        let mut request = self.shared.settings.lock().unwrap();
        if request.common == *settings && request.rate == rate {
            return;
        }
        request.common = settings.clone();
        request.rate = rate;
        request.changed = true;
        drop(request);
        self.shared.settings_dirty.store(true, Ordering::Release);
        self.shared.changed.set();
    }

    pub fn output_settings(&self, output: OutputIdentity, settings: &PlaybackSettings, rate: i32) {
        let controls = self.shared.bindings();
        if !controls.iter().any(|control| {
            control.binding.output.identity == output
                && control.alive.load(Ordering::Relaxed)
                && !control.remove.load(Ordering::Relaxed)
        }) {
            return;
        }
        let mut request = self.shared.settings.lock().unwrap();
        if let Some(existing) = request
            .outputs
            .iter_mut()
            .find(|entry| entry.output == output)
        {
            if existing.settings == *settings && existing.rate == rate {
                return;
            }
            existing.settings = settings.clone();
            existing.rate = rate;
        } else {
            request.outputs.push(OutputSettings {
                output,
                settings: settings.clone(),
                rate,
            });
        }
        request.changed = true;
        drop(request);
        self.shared.settings_dirty.store(true, Ordering::Release);
        self.shared.changed.set();
    }

    pub fn finished(&self) -> bool {
        self.shared.finished.load(Ordering::Relaxed)
    }

    pub fn device_invalidated(&self) -> bool {
        self.shared.device_error.load(Ordering::Relaxed)
    }
}

impl Drop for VideoSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerWake {
    Control,
    Timer,
    Budget,
    Decoded,
    Flushed,
    Capacity,
}

pub(crate) struct WaitEntry {
    kind: OwnerWake,
    identity: PresenterIdentity,
}

pub(crate) struct OwnerWaitSet {
    pub(crate) handles: Vec<windows::Win32::Foundation::HANDLE>,
    pub(crate) entries: Vec<WaitEntry>,
}

impl OwnerWaitSet {
    fn new() -> Self {
        Self {
            handles: Vec::with_capacity(16),
            entries: Vec::with_capacity(16),
        }
    }

    fn clear(&mut self) {
        self.handles.clear();
        self.entries.clear();
    }

    fn add(
        &mut self,
        handle: windows::Win32::Foundation::HANDLE,
        kind: OwnerWake,
        identity: PresenterIdentity,
    ) -> Result<()> {
        if handle.0.is_null() || handle.0 as isize == -1 {
            return Err(Error::new("invalid owner wait handle"));
        }
        if self.handles.contains(&handle) {
            return Err(Error::new("duplicate owner wait handle"));
        }
        if self.handles.len() == MAXIMUM_WAIT_OBJECTS as usize {
            return Err(Error::new("owner wait handle budget exceeded"));
        }
        self.handles.push(handle);
        self.entries.push(WaitEntry { kind, identity });
        Ok(())
    }

    fn wait(&self, timeout: u32) -> Result<Option<WaitEntry>> {
        let result = unsafe { WaitForMultipleObjects(&self.handles, false, timeout) };
        if result == WAIT_TIMEOUT {
            return Ok(None);
        }
        if result == WAIT_FAILED {
            return Err(Error::new("owner wait failed"));
        }
        let index = result.0 as usize;
        let base = WAIT_OBJECT_0.0 as usize;
        if index < base || index >= base + self.entries.len() {
            return Err(Error::new("owner wait failed"));
        }
        let entry = &self.entries[index - base];
        Ok(Some(WaitEntry {
            kind: entry.kind,
            identity: entry.identity,
        }))
    }
}

pub(crate) fn propvariant_i64(value: i64) -> PROPVARIANT {
    {
        let inner = PROPVARIANT_0_0 {
            vt: VT_I8,
            wReserved1: 0,
            wReserved2: 0,
            wReserved3: 0,
            Anonymous: PROPVARIANT_0_0_0 { hVal: value },
        };
        let mut outer = PROPVARIANT_0::default();
        outer.Anonymous = core::mem::ManuallyDrop::new(inner);
        PROPVARIANT { Anonymous: outer }
    }
}

pub(crate) const MF_E_INVALIDREQUEST_HR: u32 = 0xC00D_36B2;

pub(crate) fn retry_mf_invalid_request<F>(mut op: F) -> windows::core::Result<()>
where
    F: FnMut() -> windows::core::Result<()>,
{
    let mut last = Ok(());
    for attempt in 0..12 {
        match op() {
            Ok(()) => return Ok(()),
            Err(err) if err.code().0 as u32 == MF_E_INVALIDREQUEST_HR => {
                last = Err(err);
                if attempt < 4 {
                    std::thread::yield_now();
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
            Err(err) => return Err(err),
        }
    }
    last
}

pub(crate) fn open_video_reader(wide: &[u16], native: &AdapterDomain, hw: bool) -> Result<(Reader, VideoFormat)> {
    let callback_shared = CallbackShared::new()?;
    let callback_interface: IMFSourceReaderCallback = ReaderCallback {
        shared: callback_shared.clone(),
    }
    .into();
    let mut attributes: Option<IMFAttributes> = None;
    hr(
        unsafe { MFCreateAttributes(&mut attributes, 4) },
        "MF attributes",
    )?;
    let attributes = attributes.ok_or_else(|| Error::new("MF attributes"))?;
    let callback_unknown: windows::core::IUnknown =
        callback_interface.cast().map_err(|error| {
            Error::new(format!("async callback HRESULT={}", error.code().0 as u32))
        })?;
    hr(
        unsafe { attributes.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback_unknown) },
        "async callback",
    )?;
    if hw {
        let manager = native
            .manager
            .as_ref()
            .ok_or_else(|| Error::new("D3D11 DXGI device manager unavailable"))?;
        let manager_unknown: windows::core::IUnknown = manager.cast().map_err(|error| {
            Error::new(format!("same GPU manager HRESULT={}", error.code().0 as u32))
        })?;
        hr(
            unsafe { attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager_unknown) },
            "same GPU manager",
        )?;
    }
    hr(
        unsafe {
            attributes.SetUINT32(
                &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
                if hw { 1 } else { 0 },
            )
        },
        "hardware transforms",
    )?;
    hr(
        unsafe {
            attributes.SetUINT32(
                &MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
                if hw { 0 } else { 1 },
            )
        },
        "video processing mode",
    )?;
    // frame-rust sets low-latency on its source-reader attributes too:
    // it trims decoder lookahead/buffering, which is pure surface-pool
    // waste on a wallpaper that must not lag a reveal.
    let _ = unsafe { attributes.SetUINT32(&MF_LOW_LATENCY, 1) };
    let reader = hr(
        unsafe {
            MFCreateSourceReaderFromURL(windows::core::PCWSTR(wide.as_ptr()), &attributes)
        },
        "open local video",
    )?;
    let format = crate::d3d::configure_reader(&reader, native, hw)?;
    if hw && format.is_software() && native.manager.is_some() {
        drop(reader);
        return open_video_reader(wide, native, false);
    }
    Ok((
        Reader {
            reader: Some(reader),
            callback_interface: Some(callback_interface),
            callback: Some(callback_shared),
            pending: false,
            flushing: false,
            closed: false,
        },
        format,
    ))
}

pub(crate) fn build_producer_compatibility(
    native: &AdapterDomain,
    asset: AssetRevision,
    format: &VideoFormat,
    timeline: u64,
    epoch: u64,
    rate: i32,
) -> ProducerCompatibility {
    ProducerCompatibility {
        adapter: native.identity,
        device: Interface::as_raw(&native.device) as usize as u64,
        asset,
        format: DecodeProfile {
            width: format.width,
            height: format.height,
            rate: format.rate,
            denominator: format.denominator,
            codec: format.codec.data1,
            profile: format.profile,
            subtype: if format.is_bgra {
                MFVideoFormat_RGB32.data1
            } else {
                MFVideoFormat_NV12.data1
            },
            aperture: litewall_core::coverage::Rect::new(
                format.source.left,
                format.source.top,
                format.source.right,
                format.source.bottom,
            ),
            color: (format.yuv_matrix << 8) | format.nominal_range,
            stream: MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
        },
        timeline,
        epoch,
        suspension: 1,
        rate_milli: rate as u32,
    }
}

pub(crate) struct MediaOwner {
    pub(crate) shared: Arc<MediaShared>,
    pub(crate) domains: Vec<DomainState>,
    /// readers replaced by a hot swap: closed in the background, reaped off the command path
    pub(crate) retired_readers: Vec<Reader>,
    /// outgoing producers held open for a reveal (item 1), by domain index. Their
    /// readers are NOT in `retired_readers` until the reveal ends; `begin_empty`
    /// skips these domains so they are not retired mid-reveal.
    pub(crate) held_reveal_domains: Vec<usize>,
    pub(crate) presenters: Vec<PresenterRecord>,
    pub(crate) dispatch: PresenterDispatcher,
    pub(crate) ledger: AdapterDomains,
    pub(crate) next_producer: u64,
    pub(crate) timer: Option<OwnedHandle>,
    pub(crate) armed_due: Option<i64>,
    pub(crate) qos: ThreadQos,
    pub(crate) audio: crate::audio::AudioController,
    pub(crate) audio_domain: Option<usize>,
    pub(crate) fps_cap: u32,
    pub(crate) adaptive: AdaptiveDirective,
    pub(crate) initial_info: bool,
    pub(crate) was_active: bool,
    pub(crate) waits: OwnerWaitSet,
}

impl MediaOwner {
    fn new(shared: Arc<MediaShared>) -> Self {
        let mut audio = crate::audio::AudioController::new();
        // frame-rust spectrum: analysis stays off unless a consumer enables
        // it — the analyzer costs CPU on every audio buffer and nothing in
        // the studio reads it yet. The controller publishes into the shared
        // cell (single source) once enabled.
        audio.share_spectrum_cell(shared.spectrum.clone());
        let cfg_audio = shared.config.settings.audio.clone();
        let cfg_rate = shared.config.settings.rate_milli;
        let fps_cap = shared.config.settings.fps_cap;
        let adaptive = *shared.adaptive.lock().unwrap();
        audio.set_settings(&cfg_audio, cfg_rate);
        Self {
            shared,
            domains: Vec::new(),
            retired_readers: Vec::new(),
            held_reveal_domains: Vec::new(),
            presenters: Vec::new(),
            dispatch: PresenterDispatcher::new(),
            ledger: AdapterDomains::new(),
            next_producer: 0,
            timer: None,
            armed_due: None,
            qos: ThreadQos::new(),
            audio,
            audio_domain: None,
            fps_cap,
            adaptive,
            initial_info: true,
            was_active: false,
            waits: OwnerWaitSet::new(),
        }
    }

    fn finish(&mut self) {
        self.audio.stop_worker();
        self.presenters.clear();
        self.domains.clear();
        self.timer = None;
        self.shared.finished.store(true, Ordering::Relaxed);
        for control in self.shared.bindings() {
            control.alive.store(false, Ordering::Relaxed);
            control.retired.store(true, Ordering::Relaxed);
            if !control.retirement_notified.swap(true, Ordering::Relaxed) {
                self.shared
                    .post(VIDEO_RETIRED_MESSAGE, &control.binding.output);
            }
        }
    }

    fn run(&mut self) -> Result<()> {
        self.shared.owner_tid.store(
            u64::from(unsafe { GetCurrentThreadId() }),
            Ordering::Relaxed,
        );
        self.qos.set(QosMode::Deadline);
        self.install_pending()?;
        if self.presenters.is_empty() {
            return Err(Error::new("at least one supported consumer"));
        }
        let timer_raw = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
            .or_else(|_| CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS))
        };
        let timer = hr(timer_raw, "active video deadline")?;
        self.timer =
            Some(OwnedHandle::new(timer).ok_or_else(|| Error::new("active video deadline"))?);
        self.update_info();
        while !self.shared.stop.load(Ordering::Relaxed) {
            self.service_native_refresh();
            if self.shared.trim_requested.swap(false, Ordering::AcqRel) {
                // IDXGIDevice3::Trim costs ~16 ms per adapter; hold it while a transition is
                // on screen (a hot swap asks for it) and run it once the reveal is over.
                let transitioning = self.presenters.iter().any(|presenter| {
                    !presenter.retired
                        && presenter
                            .native
                            .as_ref()
                            .is_some_and(|native| native.transition_active())
                });
                if transitioning {
                    self.shared.trim_requested.store(true, Ordering::Release);
                } else {
                    for domain in &self.domains {
                        if !domain.retiring && !domain.closed {
                            if let Some(native) = &domain.native {
                                native.trim();
                            }
                        }
                    }
                }
            }
            if self
                .shared
                .device_invalidation_requested
                .swap(false, Ordering::Relaxed)
            {
                if let Some(index) = self
                    .domains
                    .iter()
                    .position(|domain| !domain.retiring && domain.native.is_some())
                {
                    self.fail_domain(index, "test scoped device invalidation", true);
                }
            }
            if self.initial_info {
                self.initial_info = false;
                self.update_info();
            }
            self.service_settings();
            self.service_adaptive();
            self.service_live_controls();
            self.service_swaps();
            self.install_pending()?;
            self.audio
                .set_fullscreen(self.shared.fullscreen_active.load(Ordering::Relaxed));
            self.audio.tick_auto_mute();
            if self
                .shared
                .snapshot_requested
                .swap(false, Ordering::Relaxed)
            {
                self.update_info();
                self.shared.snapshot_done.set();
            }
            self.process_samples();
            let mut expiry_deadline = i64::MAX;
            let mut content_deadline = i64::MAX;
            self.probe_occluded_presenters(&mut expiry_deadline);
            self.update_presenter_admissions(&mut expiry_deadline);
            self.update_domain_resume();
            self.schedule_presenters(&mut content_deadline);
            self.probe_capacity();
            let mut active = false;
            let mut any_video_eligible = false;
            let mut primary_video_pts: Option<i64> = None;
            let mut blocked = false;
            let mut due = false;
            for index in 0..self.presenters.len() {
                if self.presenters[index].retired {
                    continue;
                }
                let identity = self.presenters[index].identity;
                let domain_idx = self.presenters[index].domain;
                let (eligible, waiting, has_due) = match self.dispatch.find(identity) {
                    Some(state) => (
                        state.eligible,
                        state.eligible && state.capacity_waiting && !state.capacity_ready,
                        state.due.is_some(),
                    ),
                    None => continue,
                };
                if !eligible || waiting {
                    if let Some(state) = self.dispatch.find_mut(identity) {
                        state.due = None;
                        state.pending = false;
                    }
                }
                let is_active = eligible && !waiting;
                active |= is_active;
                let settled_image = matches!(
                    self.domains[domain_idx].producer.media,
                    DomainMedia::Image {
                        pixels: None,
                        sent: true,
                        ..
                    }
                ) && self.presenters[index].presents > 0
                    && self.presenters[index].current.is_none();
                if eligible
                    && !self.presenters[index].preunlock_priming
                    && !settled_image
                    && matches!(
                        self.domains[domain_idx].producer.media,
                        DomainMedia::Video
                    )
                {
                    any_video_eligible = true;
                    if self.audio_domain == Some(domain_idx) {
                        primary_video_pts =
                            Some(self.domains[domain_idx].producer.timeline.last_pts);
                    }
                }
                blocked |= waiting;
                due |= has_due;
            }
            for domain in &mut self.domains {
                if domain.fanout.as_ref().is_none_or(|fanout| !fanout.useful()) {
                    domain.running = false;
                }
            }
            self.shared
                .counters
                .presentation_waiting
                .store(blocked, Ordering::Relaxed);
            self.shared.counters.active.store(active, Ordering::Relaxed);
            self.shared.counters.due.store(due, Ordering::Relaxed);
            if let Some(pts) = primary_video_pts {
                self.audio.sync_position(pts);
            }
            self.audio.set_playback_active(any_video_eligible);
            self.shared
                .audio_muted_effective
                .store(self.audio.effective_muted(), Ordering::Relaxed);
            self.present_next()?;
            // Present every other consumer that is due in the same wake: one shared decoder
            // feeding three outputs used to present round-robin, one output per decode —
            // 10 fps per monitor for a 30 fps video. All due consumers get their frame now.
            for _ in 1..self.presenters.len() {
                if !self.dispatch.any_ready(now_ticks()) {
                    break;
                }
                self.present_next()?;
            }
            self.service_transitions(&mut content_deadline);
            self.settle_static_images();
            let mut motion_active = false;
            for p in &self.presenters {
                if p.retired {
                    continue;
                }
                let Some(state) = self.dispatch.find(p.identity) else {
                    continue;
                };
                if !state.eligible || (state.capacity_waiting && !state.capacity_ready) {
                    continue;
                }
                let transitioning = p.native.as_ref().is_some_and(|n| n.transition_active());
                let settled_image = matches!(
                    self.domains[p.domain].producer.media,
                    DomainMedia::Image {
                        pixels: None,
                        sent: true,
                        ..
                    }
                ) && p.presents > 0
                    && p.current.is_none()
                    && !transitioning;
                if !settled_image {
                    motion_active = true;
                    break;
                }
            }
            self.request_reads();
            let domain_count = self.domains.len();
            for index in 0..domain_count {
                self.begin_empty(index);
                self.retire_progress(index);
            }
            self.notify_retirements();
            self.set_timer_deadline(content_deadline)?;
            let mut any_image_settling = false;
            for domain_idx in 0..self.domains.len() {
                if !self.domains[domain_idx].retiring
                    && !self.domains[domain_idx].closed
                    && matches!(
                        self.domains[domain_idx].producer.media,
                        DomainMedia::Image {
                            sent: true,
                            pixels: Some(_),
                            ..
                        }
                    )
                {
                    any_image_settling = true;
                    break;
                }
            }
            if any_image_settling {
                expiry_deadline = expiry_deadline.min(now_ticks() + 200_000);
            }
            let wake_at = self.build_wait_set(expiry_deadline)?;
            let mut timeout = u32::MAX;
            if wake_at != i64::MAX {
                let ticks = wake_at - now_ticks();
                timeout =
                    u32::try_from(((ticks.max(0) + 9_999) / 10_000).max(0)).unwrap_or(u32::MAX);
            }
            let quiescent = !motion_active
                && !blocked
                && !self.shared.counters.read_pending.load(Ordering::Relaxed)
                && self.armed_due.is_none();
            if motion_active {
                self.was_active = true;
            } else if quiescent && self.was_active {
                self.was_active = false;
                for presenter in &mut self.presenters {
                    if !presenter.retired {
                        if let Some(native) = &mut presenter.native {
                            native.release_input_views();
                        }
                    }
                }
                for domain in &mut self.domains {
                    if !domain.retiring && !domain.closed {
                        if let Some(native) = &domain.native {
                            native.trim();
                        }
                    }
                }
            }
            let target_qos = if quiescent {
                QosMode::Eco
            } else if self.adaptive.boot_boost || !self.adaptive.media_eco_qos {
                QosMode::Deadline
            } else {
                QosMode::Eco
            };
            if self.qos.set(target_qos) {
                self.update_info();
            }
            let wake = self.waits.wait(timeout)?;
            if let Some(wake) = &wake {
                match wake.kind {
                    OwnerWake::Capacity => {
                        let _ = self.dispatch.available(wake.identity);
                    }
                    OwnerWake::Timer => {
                        self.armed_due = None;
                        self.shared
                            .counters
                            .frame_timer
                            .store(false, Ordering::Relaxed);
                    }
                    OwnerWake::Budget => {
                        if let Some(index) = self.domains.iter().position(|domain| {
                            !domain.retiring && domain.lease.device == wake.identity.adapter
                        }) {
                            let result = self.domains[index]
                                .native
                                .as_ref()
                                .map(|native| {
                                    let first = native.check_vram_budget();
                                    if first.is_err() {
                                        native.trim();
                                        native.check_vram_budget()
                                    } else {
                                        first
                                    }
                                })
                                .unwrap_or(Ok(()));
                            if let Err(error) = result {
                                let reason = capability::describe(&error);
                                self.fail_domain(index, &reason, false);
                            }
                        }
                    }
                    _ => {}
                }
            }
            for index in 0..self.domains.len() {
                if self.domains[index].retiring || self.domains[index].closed {
                    continue;
                }
                let domain = &self.domains[index];
                if domain.producer.source.pending
                    && domain.fanout.as_ref().is_some_and(|fanout| fanout.useful())
                    && now_ticks() - domain.producer.pending_since >= READ_TIMEOUT_TICKS
                {
                    self.fail_domain(index, "visible media read timeout", false);
                }
            }
        }
        self.set_timer_deadline(i64::MAX)?;
        self.shared.counters.due.store(false, Ordering::Relaxed);
        self.shared.counters.active.store(false, Ordering::Relaxed);
        for index in 0..self.presenters.len() {
            self.retire_presenter(index, false);
        }
        for index in 0..self.domains.len() {
            self.begin_empty(index);
        }
        let end = now_ticks() + RETIREMENT_TICKS;
        loop {
            let mut done = true;
            for index in 0..self.domains.len() {
                self.retire_progress(index);
                if !self.domains[index].closed {
                    done = false;
                }
            }
            if done {
                break;
            }
            if now_ticks() >= end {
                return Err(Error::new("owner domain teardown timeout"));
            }
            let mut waits = OwnerWaitSet::new();
            waits.add(
                self.shared.changed.get(),
                OwnerWake::Control,
                PresenterIdentity::default(),
            )?;
            for domain in &self.domains {
                if domain.producer.source.flushing && !domain.quarantined {
                    let mut key = PresenterIdentity::default();
                    key.adapter = domain.lease.device;
                    if let Some(callback) = &domain.producer.source.callback {
                        waits.add(callback.flushed.get(), OwnerWake::Flushed, key)?;
                    }
                }
            }
            let _ = waits.wait(33);
        }
        self.update_info();
        self.presenters.clear();
        self.domains.clear();
        Ok(())
    }

    fn install_pending(&mut self) -> Result<()> {
        let controls = self.shared.bindings();
        for control in &controls {
            if !control.installed.load(Ordering::Relaxed)
                && control.alive.load(Ordering::Relaxed)
                && !control.remove.load(Ordering::Relaxed)
            {
                if let Err(error) = self.install(control.clone()) {
                    let reason = capability::describe(&error);
                    control.alive.store(false, Ordering::Relaxed);
                    control.retired.store(true, Ordering::Relaxed);
                    control.binding.output.admission.close();
                    self.shared.output_errors.lock().unwrap().insert(
                        control.binding.output.identity.id,
                        (control.binding.output.identity, reason.clone()),
                    );
                    self.shared
                        .post(VIDEO_FAILED_MESSAGE, &control.binding.output);
                    if controls.len() == 1 && self.domains.is_empty() {
                        return Err(Error::new(reason));
                    }
                }
            }
        }
        for control in controls {
            if !control.installed.load(Ordering::Relaxed) && control.remove.load(Ordering::Relaxed)
            {
                control.alive.store(false, Ordering::Relaxed);
                control.retired.store(true, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    fn install(&mut self, control: Arc<BindingControl>) -> Result<()> {
        let binding = control.binding.clone();
        let asset = if binding.assignment.path.is_empty() {
            self.shared.config.clone()
        } else {
            binding.assignment.clone()
        };
        let mut rate = if binding.effective_rate != 0 {
            binding.effective_rate
        } else {
            asset.settings.rate_milli
        };
        {
            let settings = self.shared.settings.lock().unwrap();
            if let Some(request) = settings
                .outputs
                .iter()
                .find(|request| request.output == binding.output.identity)
            {
                rate = request.rate;
            }
        }
        let owning = AdapterDomain::owning_adapter(binding.window)?;
        let description = hr(unsafe { owning.GetDesc1() }, "owning adapter LUID")?;
        let physical = litewall_win::mapping::luid(description.AdapterLuid);
        if binding.expected_adapter != 0 && binding.expected_adapter != physical {
            return Err(Error::new(format!(
                "output adapter mapping changed: expected LUID {} but presenter monitor resolves to LUID {}",
                binding.expected_adapter, physical
            )));
        }
        let lease = self
            .ledger
            .acquire(physical, binding.output.generations.graphics)
            .ok_or_else(|| Error::new("stale or retiring adapter generation"))?;
        let mut selected = None;
        for (index, domain) in self.domains.iter().enumerate() {
            if domain.lease == lease
                && !domain.retiring
                && !domain.closed
                && domain.assignment.kind == asset.kind
                && domain.assignment.path == asset.path
                && domain.assignment.settings.rate_milli == asset.settings.rate_milli
                && domain.assignment.settings.behavior == asset.settings.behavior
                && domain.effective_rate == rate
                && domain.producer.assignment_epoch == binding.output.generations.media
            {
                selected = Some(index);
                break;
            }
        }
        let domain_index = match selected {
            Some(index) => index,
            None => self.create_domain(lease, owning, &asset, rate, &binding)?,
        };
        if self.domains[domain_index].producer.assignment_epoch != binding.output.generations.media
        {
            return Err(Error::new("compatible assignment playback epoch"));
        }
        let token = self.domains[domain_index]
            .fanout
            .as_ref()
            .ok_or_else(|| Error::new("compatible producer sharing domain"))?
            .token();
        let mut identity = PresenterIdentity {
            output: binding.output.identity,
            presenter: binding.output.generations.host,
            adapter: lease.device,
            producer: token.producer,
        };
        self.dispatch.add(identity);
        let native_domain = self.domains[domain_index]
            .native
            .clone()
            .ok_or_else(|| Error::new("native adapter domain"))?;
        let fit = if binding.fit.is_empty() {
            self.shared.config.fit.clone()
        } else {
            binding.fit.clone()
        };
        let mut native = match VideoPresenter::new(native_domain, binding.window) {
            Ok(native) => native,
            Err(error) => {
                let _ = self.dispatch.retire(identity, false);
                let _ = self.dispatch.erase(identity);
                return Err(error);
            }
        };
        native.visual(&asset.settings.visual);
        native.set_render_scale(
            self.adaptive.render_scale_pct,
            self.adaptive.max_swapchain_size,
        );
        if let Err(error) = native.prepare(&self.domains[domain_index].producer.format, &fit) {
            let can_sw_fallback = !self.domains[domain_index].producer.format.is_software()
                && !self.domains[domain_index].sw_fallback_attempted
                && matches!(self.domains[domain_index].producer.media, DomainMedia::Video);
            let _ = self.dispatch.retire(identity, false);
            let _ = self.dispatch.erase(identity);
            if !can_sw_fallback || self.fallback_domain_to_software(domain_index).is_err() {
                return Err(error);
            }
            let refreshed_token = self.domains[domain_index]
                .fanout
                .as_ref()
                .ok_or_else(|| Error::new("compatible producer sharing domain"))?
                .token();
            identity.producer = refreshed_token.producer;
            self.dispatch.add(identity);
            if let Err(retry_err) =
                native.prepare(&self.domains[domain_index].producer.format, &fit)
            {
                let _ = self.dispatch.retire(identity, false);
                let _ = self.dispatch.erase(identity);
                return Err(retry_err);
            }
        }
        let compatibility = self.domains[domain_index]
            .fanout
            .as_ref()
            .map(|fanout| fanout.compatibility().clone())
            .ok_or_else(|| Error::new("compatible producer sharing domain"))?;
        if !self.domains[domain_index]
            .fanout
            .as_mut()
            .ok_or_else(|| Error::new("compatible producer sharing domain"))?
            .attach(identity, &compatibility)
        {
            let _ = self.dispatch.retire(identity, false);
            let _ = self.dispatch.erase(identity);
            return Err(Error::new("compatible producer membership"));
        }
        self.presenters.push(PresenterRecord {
            control: control.clone(),
            domain: domain_index,
            output: binding.output.clone(),
            identity,
            native: Some(native),
            current: None,
            gpu_key: None,
            complete: None,
            demand: policy::Demand::default(),
            previously_active: false,
            first: true,
            first_after_loop: false,
            rendered: false,
            previous_present_us: 0,
            last_submit_ticks: 0,
            next_cap_due_ticks: 0,
            last_occlusion_probe: 0,
            submitted_at: 0,
            presents: 0,
            width: self.domains[domain_index].producer.format.width,
            height: self.domains[domain_index].producer.format.height,
            fit,
            transition_last_sample: None,
            transition_complete: None,
            transition_next_tick: 0,
            transition_old_domain: None,
            transition_old_identity: None,
            transition_old_format: None,
            transition_old_seq: 0,
            traced_revision: u64::MAX,
            retired: false,
            preunlock_priming: false,
        });
        control.installed.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn build_producer_for_asset(
        &mut self,
        native: &Arc<AdapterDomain>,
        asset: &Config,
        rate: i32,
        media_generation: u64,
        force_sw: bool,
        preloaded: Option<crate::preloader::PreloadedAsset>,
    ) -> Result<(ProducerState, ProducerFanout<SamplePayload>, bool)> {
        self.next_producer += 1;
        let producer_id = self.next_producer;
        let mut producer = ProducerState {
            id: producer_id,
            asset_file: None,
            source: Reader::new(),
            timeline: policy::Timeline::new(),
            epoch: 1,
            assignment_epoch: media_generation,
            generations: Generations {
                media: media_generation,
                ..Default::default()
            },
            format: VideoFormat::default(),
            media: DomainMedia::Video,
            eos: false,
            trimmed: false,
            empty_reads: 0,
            corrupt_reads: 0,
            resolved_width: 0,
            resolved_height: 0,
            decoder_array_size: 0,
            pending_since: 0,
        };
        let wide = to_wide(&asset.path);
        let file = hr(
            unsafe {
                CreateFileW(
                    windows::core::PCWSTR(wide.as_ptr()),
                    0x8000_0000,
                    FILE_SHARE_READ,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            },
            "stable local asset revision lease",
        )?;
        producer.asset_file = Some(
            OwnedHandle::new(file)
                .ok_or_else(|| Error::new("stable local asset revision lease"))?,
        );
        let facts =
            litewall_win::fileio::file_facts(std::path::Path::new(&asset.path)).unwrap_or_default();
        let format = if asset.kind == "gif" {
            let (frames, delays_100ns, width, height) = match preloaded {
                Some(crate::preloader::PreloadedAsset::Gif {
                    frames,
                    delays_100ns,
                    width,
                    height,
                }) => (frames, delays_100ns, width, height),
                _ => {
                    let anim = litewall_win::imaging::decode_gif(std::path::Path::new(&asset.path))?;
                    let delays_100ns: Vec<i64> = anim
                        .frames
                        .iter()
                        .map(|f| i64::from(f.delay_ms.max(20)) * 10_000)
                        .collect();
                    let frames: Vec<Arc<Vec<u8>>> =
                        anim.frames.into_iter().map(|f| Arc::new(f.pixels)).collect();
                    (frames, delays_100ns, anim.width, anim.height)
                }
            };
            let frame_count = frames.len();
            producer.media = DomainMedia::Gif {
                frames,
                delays_100ns,
                index: 0,
                pts_cursor: 0,
                loop_index: 0,
            };
            let mut fmt = VideoFormat {
                width,
                height,
                rate: 60,
                denominator: 1,
                is_bgra: true,
                source: windows::Win32::Foundation::RECT {
                    left: 0,
                    top: 0,
                    right: width as i32,
                    bottom: height as i32,
                },
                ..Default::default()
            };
            fmt.json
                .set("codec", "GIF")
                .set("width", f64::from(width))
                .set("height", f64::from(height))
                .set("frames", frame_count as f64);
            fmt
        } else if asset.kind == "image" {
            let (pixels, width, height) = match preloaded {
                Some(crate::preloader::PreloadedAsset::Image {
                    pixels,
                    width,
                    height,
                }) => (pixels, width, height),
                _ => {
                    let still = litewall_win::imaging::read_still(
                        std::path::Path::new(&asset.path),
                        7680,
                        4320,
                    )?;
                    (Arc::new(still.pixels), still.width, still.height)
                }
            };
            producer.media = DomainMedia::Image {
                pixels: Some(pixels),
                width,
                height,
                sent: false,
            };
            let mut fmt = VideoFormat {
                width,
                height,
                rate: 1,
                denominator: 1,
                is_bgra: true,
                source: windows::Win32::Foundation::RECT {
                    left: 0,
                    top: 0,
                    right: width as i32,
                    bottom: height as i32,
                },
                ..Default::default()
            };
            fmt.json
                .set("codec", "Image")
                .set("width", f64::from(width))
                .set("height", f64::from(height));
            fmt
        } else {
            require(
                std::path::Path::new(&asset.path).is_file(),
                "local media file",
            )?;
            let tr = std::time::Instant::now();
            let (source_reader, format) = if force_sw {
                open_video_reader(&wide, native, false)?
            } else {
                match open_video_reader(&wide, native, true) {
                    Ok(pair) => pair,
                    Err(_) => open_video_reader(&wide, native, false)?,
                }
            };
            if std::env::var_os("RW_DEBUG").is_some() {
                eprintln!("swap_t: open_video_reader {}ms", tr.elapsed().as_millis());
            }
            producer.source = source_reader;
            format
        };
        producer.format = format.clone();
        producer.timeline = policy::Timeline::new();
        producer.timeline.rate(rate, None)?;
        let compatibility = build_producer_compatibility(
            native,
            AssetRevision {
                path: asset.path.clone(),
                volume: u64::from(facts.volume),
                file: facts.file_id,
                size: facts.size,
                modified: facts.modified,
            },
            &format,
            producer_id,
            producer.epoch,
            rate,
        );
        let mut fanout = ProducerFanout::new(
            compatibility,
            ResourceIdentity {
                id: producer_id,
                generation: media_generation,
            },
        );
        fanout.set_surface_budget(self.adaptive.buffered_frames);
        let sw_attempted = asset.kind == "gif" || asset.kind == "image" || force_sw;
        Ok((producer, fanout, sw_attempted))
    }

    fn create_domain(
        &mut self,
        lease: Lease,
        owning: windows::Win32::Graphics::Dxgi::IDXGIAdapter1,
        asset: &Config,
        rate: i32,
        binding: &Binding,
    ) -> Result<usize> {
        let native = self
            .domains
            .iter()
            .find(|domain| domain.lease == lease && !domain.closed && domain.native.is_some())
            .and_then(|domain| domain.native.clone());
        let native = match native {
            Some(native) => native,
            None => Arc::new(AdapterDomain::new(owning, lease.device)?),
        };
        let force_sw = self.shared.force_software_decode.load(Ordering::Relaxed);
        let (mut producer, fanout, sw_attempted) = self.build_producer_for_asset(
            &native,
            asset,
            rate,
            binding.output.generations.media,
            force_sw,
            None,
        )?;
        producer.generations = binding.output.generations;
        native.check_budget()?;
        self.domains.push(DomainState {
            lease,
            native: Some(native),
            assignment: asset.clone(),
            effective_rate: rate,
            producer,
            fanout: Some(fanout),
            running: false,
            retiring: false,
            closed: false,
            quarantined: false,
            removed: false,
            retirement_end: 0,
            failure: String::new(),
            closed_reads: 0,
            closed_decoded: 0,
            closed_high_water: 0,
            sw_fallback_attempted: sw_attempted,
            post_warmup_trimmed: false,
        });
        let created = self.domains.len() - 1;
        self.reconcile_audio_domain();
        self.sync_shared_hardware_state();
        Ok(created)
    }

    fn sync_shared_hardware_state(&self) {
        use litewall_core::adaptive::HardwareTier;
        let mut worst: Option<HardwareTier> = None;
        let mut any_sw = false;
        for domain in &self.domains {
            if domain.closed || domain.retiring {
                continue;
            }
            if matches!(domain.producer.media, DomainMedia::Video)
                && domain.producer.format.is_software()
            {
                any_sw = true;
            }
            if let Some(native) = &domain.native {
                worst = Some(match (worst, native.hardware_tier) {
                    (None, t) => t,
                    (Some(HardwareTier::Legacy), _) | (_, HardwareTier::Legacy) => {
                        HardwareTier::Legacy
                    }
                    (Some(HardwareTier::Standard), _) | (_, HardwareTier::Standard) => {
                        HardwareTier::Standard
                    }
                    _ => HardwareTier::Modern,
                });
            }
        }
        if let Some(tier) = worst {
            self.shared
                .detected_tier
                .store(tier.to_u8(), Ordering::Release);
        }
        self.shared
            .sw_decode_active
            .store(any_sw, Ordering::Relaxed);
    }

    fn reconcile_audio_domain(&mut self) {
        let next = self.domains.iter().position(|d| {
            !d.retiring && !d.closed && matches!(d.producer.media, DomainMedia::Video)
        });
        if let Some(idx) = next {
            let domain = &self.domains[idx];
            self.audio
                .set_media(std::path::Path::new(&domain.assignment.path), true);
            self.audio
                .set_settings(&domain.assignment.settings.audio, domain.effective_rate);
            self.audio_domain = Some(idx);
        } else {
            if self.audio_domain.is_some() {
                self.audio.set_media(std::path::Path::new(""), false);
            }
            self.audio_domain = None;
        }
    }

    pub(crate) fn fallback_domain_to_software(&mut self, domain_index: usize) -> Result<()> {
        if domain_index >= self.domains.len() {
            return Err(Error::new("domain out of range"));
        }
        self.domains[domain_index].sw_fallback_attempted = true;
        let native_domain = self.domains[domain_index]
            .native
            .clone()
            .ok_or_else(|| Error::new("native adapter domain"))?;
        let asset_path = self.domains[domain_index].assignment.path.clone();
        let rate = self.domains[domain_index].effective_rate;
        let asset_rev = self.domains[domain_index]
            .fanout
            .as_ref()
            .map(|f| f.compatibility().asset.clone())
            .ok_or_else(|| Error::new("domain fanout missing"))?;
        let wide = to_wide(&asset_path);
        let (new_reader, new_format) = open_video_reader(&wide, &native_domain, false)?;

        for presenter in &mut self.presenters {
            if presenter.retired || presenter.domain != domain_index {
                continue;
            }
            presenter.current = None;
            presenter.gpu_key = None;
            presenter.complete = None;
            presenter.rendered = false;
            presenter.demand.cancel();
            presenter.first = true;
            presenter.first_after_loop = false;
            presenter.next_cap_due_ticks = 0;
            if let Some(state) = self.dispatch.find_mut(presenter.identity) {
                state.pending = false;
                state.gpu_pending = false;
                state.due = None;
                state.retry_at = None;
            }
            let fit = if presenter.fit.is_empty() {
                self.shared.config.fit.clone()
            } else {
                presenter.fit.clone()
            };
            if let Some(native) = presenter.native.as_mut() {
                native.prepare(&new_format, &fit)?;
            }
        }

        self.domains[domain_index].fanout = None;
        self.next_producer += 1;
        let new_producer_id = self.next_producer;
        let media_gen = {
            let domain = &mut self.domains[domain_index];
            domain.producer.id = new_producer_id;
            domain.producer.source = new_reader;
            domain.producer.timeline = policy::Timeline::new();
            domain.producer.timeline.rate(rate, None)?;
            domain.producer.epoch = 1;
            domain.producer.generations.media += 1;
            domain.producer.assignment_epoch = domain.producer.generations.media;
            domain.producer.format = new_format.clone();
            domain.producer.eos = false;
            domain.producer.trimmed = false;
            domain.producer.empty_reads = 0;
            domain.producer.corrupt_reads = 0;
            domain.producer.resolved_width = 0;
            domain.producer.resolved_height = 0;
            domain.producer.decoder_array_size = 0;
            domain.running = false;
            domain.producer.generations.media
        };
        let compatibility = build_producer_compatibility(
            &native_domain,
            asset_rev,
            &new_format,
            new_producer_id,
            1,
            rate,
        );
        let mut fanout = ProducerFanout::new(
            compatibility.clone(),
            ResourceIdentity {
                id: new_producer_id,
                generation: media_gen,
            },
        );
        fanout.set_surface_budget(self.adaptive.buffered_frames);
        let token = fanout.token();
        for presenter in &mut self.presenters {
            if presenter.retired || presenter.domain != domain_index {
                continue;
            }
            let previous = presenter.identity;
            presenter.identity.producer = token.producer;
            if let Some(state) = self.dispatch.find_mut(previous) {
                state.identity.producer = token.producer;
                state.pending = false;
                state.gpu_pending = false;
                state.due = None;
                state.retry_at = None;
            }
            let _ = fanout.attach(presenter.identity, &compatibility);
        }
        self.domains[domain_index].fanout = Some(fanout);
        self.sync_shared_hardware_state();
        self.update_info();
        Ok(())
    }

    fn service_native_refresh(&mut self) {
        if !self
            .shared
            .native_refresh_requested
            .swap(false, Ordering::Relaxed)
        {
            return;
        }
        self.shared
            .presentation_blocked_hint
            .store(false, Ordering::Relaxed);
        let mut failed = Vec::new();
        for (index, domain) in self.domains.iter().enumerate() {
            if !domain.retiring {
                if let Some(native) = &domain.native {
                    if unsafe { native.device.GetDeviceRemovedReason() }.is_err() {
                        failed.push(index);
                    }
                }
            }
        }
        for index in failed {
            self.fail_domain(
                index,
                "native device invalidated on display/power event",
                false,
            );
        }
        for index in 0..self.presenters.len() {
            if self.presenters[index].retired {
                continue;
            }
            self.presenters[index]
                .output
                .set_presentation_blocked(false);
            let identity = self.presenters[index].identity;
            if let Some(state) = self.dispatch.find_mut(identity) {
                state.capacity_waiting = false;
            }
        }
    }

    fn service_settings(&mut self) {
        if !self.shared.settings_dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let (requests, common, common_rate) = {
            let mut settings = self.shared.settings.lock().unwrap();
            if !settings.changed {
                return;
            }
            settings.changed = false;
            (
                settings.outputs.clone(),
                settings.common.clone(),
                settings.rate,
            )
        };
        let mut reblit_presenters = Vec::new();
        for index in 0..self.domains.len() {
            if self.domains[index].retiring {
                continue;
            }
            let mut setting = common.clone();
            let mut rate = common_rate;
            if !requests.is_empty() {
                setting = self.domains[index].assignment.settings.clone();
                rate = self.domains[index].effective_rate;
                for presenter in &self.presenters {
                    if presenter.domain != index || presenter.retired {
                        continue;
                    }
                    for request in &requests {
                        if request.output == presenter.output.identity {
                            setting = request.settings.clone();
                            rate = request.rate;
                        }
                    }
                }
            }
            let changed = {
                let domain = &mut self.domains[index];
                let timeline = &mut domain.producer.timeline;
                let previous = timeline.rate_milli;
                if let Err(error) = timeline.rate(rate, Some(now_ticks())) {
                    let reason = capability::describe(&error);
                    self.fail_domain(index, &reason, false);
                    continue;
                }
                domain.effective_rate = rate;
                if let Some(fanout) = domain.fanout.as_mut() {
                    fanout.set_rate(rate as u32);
                }
                domain.assignment.settings = setting.clone();
                let changed = previous != rate;
                if changed {
                    if let Some(fanout) = domain.fanout.as_mut() {
                        if let Some(frame) = fanout.latest() {
                            if let Ok(due) = timeline.deadline(frame.pts, now_ticks()) {
                                fanout.rebase(due);
                            }
                        }
                    }
                }
                changed
            };
            let _ = changed;
            let is_settled_image = matches!(
                self.domains[index].producer.media,
                DomainMedia::Image { sent: true, .. }
            );
            for (p_idx, presenter) in self.presenters.iter_mut().enumerate() {
                if presenter.domain != index || presenter.retired {
                    continue;
                }
                let mut visual = if self.domains[index].assignment.path.is_empty() {
                    common.visual
                } else {
                    self.domains[index].assignment.settings.visual
                };
                for request in &requests {
                    if request.output == presenter.output.identity {
                        visual = request.settings.visual;
                    }
                }
                if let Some(native) = presenter.native.as_mut() {
                    native.visual(&visual);
                }
                if is_settled_image {
                    reblit_presenters.push(p_idx);
                }
            }
        }
        for p_idx in reblit_presenters {
            self.reblit_image_presenter(p_idx);
        }
        if self.fps_cap != common.fps_cap {
            // Phase-preserving re-anchor (same reasoning as in
            // service_adaptive): keep the submit phase, change only
            // the interval, so a cap switch lands evenly instead of
            // bunching the next two frames together.
            let eff = litewall_core::adaptive::effective_fps_cap_full(
                common.fps_cap,
                self.adaptive.adaptive_fps_cap,
                self.adaptive.battery_fps_cap,
            );
            for presenter in &mut self.presenters {
                if presenter.retired {
                    continue;
                }
                presenter.next_cap_due_ticks = if eff > 0 && presenter.last_submit_ticks != 0 {
                    presenter.last_submit_ticks + 10_000_000i64 / i64::from(eff)
                } else {
                    0
                };
            }
        }
        self.fps_cap = common.fps_cap;
        self.audio.set_settings(&common.audio, common_rate);
        self.update_info();
    }

    fn reblit_image_presenter(&mut self, p_idx: usize) {
        if p_idx >= self.presenters.len()
            || self.presenters[p_idx].retired
            || self.presenters[p_idx].presents == 0
        {
            return;
        }
        let domain_idx = self.presenters[p_idx].domain;
        let presents = self.presenters[p_idx].presents as u32;
        let ignore_occ = self.shared.ignore_dxgi_occlusion.load(Ordering::Relaxed);
        let submit_after_blt = |native: &crate::d3d::VideoPresenter| -> i32 {
            let mut hr = native.submit(true);
            if hr == DXGI_ERROR_WAS_STILL_DRAWING_HR {
                hr = native.submit(false);
            }
            hr
        };
        let mut hr_out: Option<i32> = None;
        if let Some(native) = self.presenters[p_idx].native.as_mut() {
            if native.reblit_staging(presents).is_ok() {
                hr_out = Some(submit_after_blt(native));
            }
        }
        if hr_out.is_none() {
            let fallback = {
                let domain = &self.domains[domain_idx];
                match domain.producer.media {
                    DomainMedia::Image {
                        ref pixels,
                        width,
                        height,
                        ..
                    } => pixels
                        .clone()
                        .or_else(|| {
                            litewall_win::imaging::read_still(
                                std::path::Path::new(&domain.assignment.path),
                                7680,
                                4320,
                            )
                            .ok()
                            .map(|still| Arc::new(still.pixels))
                        })
                        .map(|buf| (buf, width, height)),
                    _ => None,
                }
            };
            if let Some((buf, width, height)) = fallback {
                if let Some(native) = self.presenters[p_idx].native.as_mut() {
                    if native
                        .render_bgra(&buf, width, height, (width as usize) * 4, presents)
                        .is_ok()
                    {
                        hr_out = Some(submit_after_blt(native));
                    }
                }
            }
        }
        if let Some(hr_val) = hr_out {
            if hr_val >= 0 && (hr_val != DXGI_STATUS_OCCLUDED_HR || ignore_occ) {
                self.presenters[p_idx].presents += 1;
                self.shared
                    .counters
                    .presents
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn settle_static_images(&mut self) {
        for domain_idx in 0..self.domains.len() {
            if self.domains[domain_idx].retiring || self.domains[domain_idx].closed {
                continue;
            }
            if !matches!(
                self.domains[domain_idx].producer.media,
                DomainMedia::Image { sent: true, .. }
            ) {
                continue;
            }
            let any_transitioning = self.presenters.iter().any(|p| {
                !p.retired
                    && p.domain == domain_idx
                    && p.native.as_ref().is_some_and(|n| n.transition_active())
            });
            if any_transitioning {
                continue;
            }
            let mut missing_eligible = false;
            let mut all_settled = true;
            let mut any_presented = false;
            for p_idx in 0..self.presenters.len() {
                if self.presenters[p_idx].retired || self.presenters[p_idx].domain != domain_idx {
                    continue;
                }
                if self.presenters[p_idx].presents > 0 && self.presenters[p_idx].current.is_some()
                {
                    let _ = self.release_gpu(p_idx);
                }
                if self.presenters[p_idx].presents > 0 {
                    any_presented = true;
                }
                let identity = self.presenters[p_idx].identity;
                let eligible = self
                    .dispatch
                    .find(identity)
                    .is_some_and(|state| state.eligible);
                let pending = self.domains[domain_idx]
                    .fanout
                    .as_mut()
                    .and_then(|f| f.pending(identity))
                    .is_some();
                if eligible && self.presenters[p_idx].presents == 0 && !pending {
                    missing_eligible = true;
                }
                if self.presenters[p_idx].current.is_some()
                    || pending
                    || (eligible && self.presenters[p_idx].presents == 0)
                {
                    all_settled = false;
                }
            }
            if missing_eligible {
                if let DomainMedia::Image { sent, .. } = &mut self.domains[domain_idx].producer.media
                {
                    *sent = false;
                }
                self.domains[domain_idx].producer.eos = false;
                continue;
            }
            if all_settled && any_presented {
                if let Some(f) = self.domains[domain_idx].fanout.as_mut() {
                    f.release_latest();
                }
                let surfaces = self.domains[domain_idx]
                    .fanout
                    .as_mut()
                    .map(|f| f.surfaces())
                    .unwrap_or(0);
                if surfaces == 0 {
                    let mut released_cpu = false;
                    if let DomainMedia::Image { pixels, .. } =
                        &mut self.domains[domain_idx].producer.media
                    {
                        if pixels.is_some() {
                            *pixels = None;
                            released_cpu = true;
                        }
                    }
                    if released_cpu {
                        if let Some(native) = &self.domains[domain_idx].native {
                            native.trim();
                        }
                        litewall_win::process::trim_working_set();
                    }
                }
            }
        }
    }

    fn service_adaptive(&mut self) {
        if !self.shared.adaptive_dirty.load(Ordering::Relaxed)
            || !self.shared.adaptive_dirty.swap(false, Ordering::AcqRel)
        {
            return;
        }
        let next = *self.shared.adaptive.lock().unwrap();
        if next.buffered_frames != self.adaptive.buffered_frames {
            let budget = next.buffered_frames;
            for domain in &mut self.domains {
                if let Some(fanout) = domain.fanout.as_mut() {
                    fanout.set_surface_budget(budget);
                }
            }
        }
        if next.adaptive_fps_cap != self.adaptive.adaptive_fps_cap
            || next.battery_fps_cap != self.adaptive.battery_fps_cap
        {
            // Phase-preserving re-anchor: hold the existing cadence
            // phase (last submit) and only change the interval. Zeroing
            // the deadline would present the next frame immediately and
            // then wait a full new period -- a visible double-gap hitch
            // on every fps switch.
            let eff = litewall_core::adaptive::effective_fps_cap_full(
                self.fps_cap,
                next.adaptive_fps_cap,
                next.battery_fps_cap,
            );
            for presenter in &mut self.presenters {
                if presenter.retired {
                    continue;
                }
                presenter.next_cap_due_ticks = if eff > 0 && presenter.last_submit_ticks != 0 {
                    presenter.last_submit_ticks + 10_000_000i64 / i64::from(eff)
                } else {
                    0
                };
            }
        }
        let scale_changed = next.render_scale_pct != self.adaptive.render_scale_pct
            || next.max_swapchain_size != self.adaptive.max_swapchain_size;
        self.adaptive = next;
        if scale_changed {
            let mut reblit = Vec::new();
            for (p_idx, presenter) in self.presenters.iter_mut().enumerate() {
                if presenter.retired {
                    continue;
                }
                let domain_idx = presenter.domain;
                if let Some(native) = presenter.native.as_mut() {
                    let prev_size = (native.swap_width, native.swap_height);
                    native.set_render_scale(
                        self.adaptive.render_scale_pct,
                        self.adaptive.max_swapchain_size,
                    );
                    if (native.swap_width, native.swap_height) != prev_size
                        && matches!(
                            self.domains[domain_idx].producer.media,
                            DomainMedia::Image { .. }
                        )
                    {
                        reblit.push(p_idx);
                    }
                }
            }
            for p_idx in reblit {
                self.reblit_image_presenter(p_idx);
            }
        }
        self.update_info();
    }

    fn service_live_controls(&mut self) {
        if !self.shared.live_dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let fit_updates = std::mem::take(&mut *self.shared.fit_updates.lock().unwrap());
        let span_crops = std::mem::take(&mut *self.shared.span_crops.lock().unwrap());
        let resizes = std::mem::take(&mut *self.shared.resizes.lock().unwrap());
        let mut changed_static = Vec::new();
        for (target, fit) in fit_updates {
            for (p_idx, presenter) in self.presenters.iter_mut().enumerate() {
                if presenter.retired {
                    continue;
                }
                if target.is_none_or(|id| id == presenter.output.identity) {
                    presenter.fit = fit.clone();
                    if let Some(native) = presenter.native.as_mut() {
                        native.set_fit(&fit);
                    }
                    changed_static.push(p_idx);
                }
            }
        }
        for (target, crop) in span_crops {
            for (p_idx, presenter) in self.presenters.iter_mut().enumerate() {
                if !presenter.retired && presenter.output.identity == target {
                    if let Some(native) = presenter.native.as_mut() {
                        native.set_span_crop(crop);
                    }
                    changed_static.push(p_idx);
                }
            }
        }
        let mut failed_resizes = Vec::new();
        for (target, w, h) in resizes {
            for (p_idx, presenter) in self.presenters.iter_mut().enumerate() {
                if !presenter.retired && presenter.output.identity == target {
                    if let Some(native) = presenter.native.as_mut() {
                        if let Err(err) = native.resize(w, h) {
                            failed_resizes.push((presenter.domain, capability::describe(&err)));
                            continue;
                        }
                        presenter.width = w.max(1);
                        presenter.height = h.max(1);
                    }
                    changed_static.push(p_idx);
                }
            }
        }
        for (domain_idx, reason) in failed_resizes {
            self.fail_domain(domain_idx, &reason, false);
        }
        changed_static.sort_unstable();
        changed_static.dedup();
        let any_live_change = !changed_static.is_empty();
        for p_idx in changed_static {
            if p_idx < self.presenters.len() {
                let domain_idx = self.presenters[p_idx].domain;
                if matches!(
                    self.domains[domain_idx].producer.media,
                    DomainMedia::Image { .. }
                ) {
                    self.reblit_image_presenter(p_idx);
                }
            }
        }
        if any_live_change {
            self.update_info();
        }
    }

    fn service_swaps(&mut self) {
        if !self.shared.swap_dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let requests = std::mem::take(&mut *self.shared.swap_requests.lock().unwrap());
        if requests.is_empty() {
            self.shared.swap_done.set();
            return;
        }
        let swap_t0 = std::time::Instant::now();
        let swap_debug = std::env::var_os("RW_DEBUG").is_some();

        // A hot swap shares one producer (one decoder, one fanout with several consumers)
        // across all targets that move to the same asset on the same adapter — the same
        // sharing `install()` does for a fresh start. Before this every output opened its
        // own decoder: three 4K decoders after any swap instead of one (~3x the memory).
        #[derive(PartialEq, Eq)]
        struct ShareKey {
            kind: String,
            path: String,
            rate_milli: i32,
            behavior: litewall_core::settings::BehaviorSettings,
            effective_rate: i32,
            lease: (u64, u64, u64),
        }
        struct SwapGroup {
            key: ShareKey,
            members: Vec<usize>,
            producer: Option<ProducerState>,
            fanout: Option<ProducerFanout<SamplePayload>>,
            format: VideoFormat,
            sw_attempted: bool,
            assignment: Config,
            effective_rate: i32,
        }
        struct PreparedSwap {
            p_idx: usize,
            old_domain_idx: usize,
            native_domain: Arc<AdapterDomain>,
            req: MediaSwapRequest,
            format: VideoFormat,
        }
        let mut groups: Vec<SwapGroup> = Vec::new();
        let mut prepared: Vec<PreparedSwap> = Vec::with_capacity(requests.len());
        let force_sw = self.shared.force_software_decode.load(Ordering::Relaxed);
        for req in requests {
            let Some(p_idx) = self
                .presenters
                .iter()
                .position(|p| !p.retired && p.output.identity == req.output)
            else {
                continue;
            };
            let old_domain_idx = self.presenters[p_idx].domain;
            let Some(native_domain) = self.domains[old_domain_idx].native.clone() else {
                *self.shared.swap_result.lock().unwrap() =
                    Err(Error::new("native adapter domain"));
                self.shared.swap_done.set();
                return;
            };
            let media_gen = self.domains[old_domain_idx].producer.assignment_epoch;
            let lease = self.domains[old_domain_idx].lease;
            let key = ShareKey {
                kind: req.assignment.kind.clone(),
                path: req.assignment.path.clone(),
                rate_milli: req.assignment.settings.rate_milli,
                behavior: req.assignment.settings.behavior.clone(),
                effective_rate: req.effective_rate,
                lease: (lease.physical, lease.device.id, lease.device.generation),
            };
            let group_idx = match groups.iter().position(|group| group.key == key) {
                Some(index) => index,
                None => {
                    let build_asset = req.assignment.clone();
                    let tb = std::time::Instant::now();
                    let built = self.build_producer_for_asset(
                        &native_domain,
                        &build_asset,
                        req.effective_rate,
                        media_gen,
                        force_sw,
                        req.preloaded.clone(),
                    );
                    if swap_debug {
                        eprintln!(
                            "swap_t: build producer p{p_idx} {}ms",
                            tb.elapsed().as_millis()
                        );
                    }
                    let (mut producer, fanout, sw_attempted) = match built {
                        Ok(v) => v,
                        Err(err) => {
                            *self.shared.swap_result.lock().unwrap() = Err(err);
                            self.shared.swap_done.set();
                            return;
                        }
                    };
                    producer.generations = self.domains[old_domain_idx].producer.generations;
                    let mut assignment = build_asset;
                    assignment.kind = match producer.media {
                        DomainMedia::Image { .. } => "image".into(),
                        DomainMedia::Gif { .. } => "gif".into(),
                        DomainMedia::Video => "video".into(),
                    };
                    let format = producer.format.clone();
                    groups.push(SwapGroup {
                        key: ShareKey {
                            kind: req.assignment.kind.clone(),
                            path: req.assignment.path.clone(),
                            rate_milli: req.assignment.settings.rate_milli,
                            behavior: req.assignment.settings.behavior.clone(),
                            effective_rate: req.effective_rate,
                            lease: (lease.physical, lease.device.id, lease.device.generation),
                        },
                        members: Vec::new(),
                        producer: Some(producer),
                        fanout: Some(fanout),
                        format,
                        sw_attempted,
                        assignment,
                        effective_rate: req.effective_rate,
                    });
                    groups.len() - 1
                }
            };
            let format = groups[group_idx].format.clone();
            let mut req = req;
            req.assignment.kind = groups[group_idx].assignment.kind.clone();
            let member = prepared.len();
            groups[group_idx].members.push(member);
            prepared.push(PreparedSwap {
                p_idx,
                old_domain_idx,
                native_domain,
                req,
                format,
            });
        }

        let mut outcome = Ok(());
        let mut group_domain: Vec<Option<usize>> = vec![None; groups.len()];
        'groups: for gi in 0..groups.len() {
            let members = groups[gi].members.clone();
            let group_size = members.len();
            let member_pidx: Vec<usize> = members.iter().map(|&m| prepared[m].p_idx).collect();
            for (position, &mi) in members.iter().enumerate() {
                let leader = position == 0;
                let p_idx = prepared[mi].p_idx;
                let old_domain_idx = prepared[mi].old_domain_idx;
                // Item 1: does this member's swap start a transition? Then the
                // outgoing producer is held for the reveal (see leader branch).
                let hold_old = prepared[mi].req.transition_ms > 0
                    && matches!(
                        self.domains[old_domain_idx].producer.media,
                        DomainMedia::Video | DomainMedia::Gif { .. }
                    );
                let ti = std::time::Instant::now();
                for _ in 0..40 {
                    match self.release_gpu(p_idx) {
                        Ok(true) => break,
                        Ok(false) => std::thread::sleep(std::time::Duration::from_millis(1)),
                        Err(_) => break,
                    }
                }
                if swap_debug {
                    eprintln!("swap_t: release_gpu p{p_idx} {}ms", ti.elapsed().as_millis());
                }
                let tsnap = std::time::Instant::now();
                self.presenters[p_idx].transition_complete = None;

                // The adaptive governor may lower fps or render scale, but a requested
                // transition always plays (hyprland's circle shows the same under load).
                let transition_ms = prepared[mi].req.transition_ms;
                if transition_ms > 0 {
                    let presents = self.presenters[p_idx].presents as u32;
                    let latest_payload = self.domains[old_domain_idx]
                        .fanout
                        .as_ref()
                        .and_then(|f| f.latest())
                        .map(|f| f.payload.clone())
                        .or_else(|| self.presenters[p_idx].transition_last_sample.clone());
                    let old_is_image = matches!(
                        self.domains[old_domain_idx].producer.media,
                        DomainMedia::Image { .. }
                    );
                    let old_fmt = self.domains[old_domain_idx].producer.format.clone();
                    if let Some(native) = self.presenters[p_idx].native.as_mut() {
                        if old_is_image {
                            let _ = native.reblit_staging(presents);
                        } else if let Some(payload) = latest_payload {
                            match payload {
                                SamplePayload::Media(ref sample) => {
                                    let _ = native.render_sample(
                                        sample,
                                        presents,
                                        old_fmt.is_bgra,
                                        old_fmt.is_sw_nv12,
                                        old_fmt.width,
                                        old_fmt.height,
                                    );
                                }
                                SamplePayload::Bgra {
                                    ref pixels,
                                    width,
                                    height,
                                } => {
                                    let _ = native.render_bgra(
                                        pixels,
                                        width,
                                        height,
                                        (width as usize) * 4,
                                        presents,
                                    );
                                }
                            }
                        }
                        native.set_transition_circle(prepared[mi].req.transition_circle);
                        let snapped = native.capture_transition_snapshot(transition_ms);
                        if std::env::var_os("RW_DEBUG").is_some() {
                            eprintln!(
                                "swap: transition_ms={transition_ms} circle={} snapshot={snapped}",
                                prepared[mi].req.transition_circle
                            );
                        }
                    }
                } else {
                    if std::env::var_os("RW_DEBUG").is_some() {
                        eprintln!("swap: transition_ms=0 (no crossfade)");
                    }
                    if let Some(native) = self.presenters[p_idx].native.as_mut() {
                        native.clear_transition_state();
                    }
                    // hard cut: any previous reveal's held producer retires now
                    self.release_transition_old(p_idx);
                }

                let fit = if prepared[mi].req.fit.is_empty() {
                    self.shared.config.fit.clone()
                } else {
                    prepared[mi].req.fit.clone()
                };
                if swap_debug {
                    eprintln!("swap_t: snapshot p{p_idx} {}ms", tsnap.elapsed().as_millis());
                }
                let tp = std::time::Instant::now();
                let format_after = prepared[mi].format.clone();
                let prep_res = {
                    let Some(native) = self.presenters[p_idx].native.as_mut() else {
                        outcome = Err(Error::new("presenter missing"));
                        break 'groups;
                    };
                    native.visual(&prepared[mi].req.assignment.settings.visual);
                    native.set_render_scale(
                        self.adaptive.render_scale_pct,
                        self.adaptive.max_swapchain_size,
                    );
                    native.prepare(&format_after, &fit)
                };
                if let Err(err) = prep_res {
                    let video_producer = groups[gi]
                        .producer
                        .as_ref()
                        .is_some_and(|p| matches!(p.media, DomainMedia::Video));
                    let can_sw = group_size == 1
                        && !format_after.is_software()
                        && !groups[gi].sw_attempted
                        && video_producer;
                    if can_sw {
                        let media_gen = groups[gi]
                            .producer
                            .as_ref()
                            .map(|p| p.assignment_epoch)
                            .unwrap_or(0);
                        match self.build_producer_for_asset(
                            &prepared[mi].native_domain,
                            &prepared[mi].req.assignment,
                            prepared[mi].req.effective_rate,
                            media_gen,
                            true,
                            None,
                        ) {
                            Ok((mut sw_prod, sw_fanout, _)) => {
                                if let Some(old) = groups[gi].producer.as_ref() {
                                    sw_prod.generations = old.generations;
                                }
                                prepared[mi].format = sw_prod.format.clone();
                                groups[gi].format = sw_prod.format.clone();
                                groups[gi].producer = Some(sw_prod);
                                groups[gi].fanout = Some(sw_fanout);
                                groups[gi].sw_attempted = true;
                                if let Err(retry_err) = self.presenters[p_idx]
                                    .native
                                    .as_mut()
                                    .ok_or_else(|| Error::new("presenter missing"))
                                    .and_then(|native| native.prepare(&groups[gi].format, &fit))
                                {
                                    outcome = Err(retry_err);
                                    break 'groups;
                                }
                            }
                            Err(_) => {
                                outcome = Err(err);
                                break 'groups;
                            }
                        }
                    } else {
                        outcome = Err(err);
                        break 'groups;
                    }
                }
                if swap_debug {
                    eprintln!("swap_t: prepare p{p_idx} {}ms", tp.elapsed().as_millis());
                }

                // Leader: put the group's producer (and its fanout) on a domain — the
                // leader's old domain in place when nobody else lives there, else a new
                // domain. Followers only attach to the shared fanout.
                if leader {
                    let only_members = !self.presenters.iter().enumerate().any(|(i, presenter)| {
                        !presenter.retired
                            && presenter.domain == old_domain_idx
                            && !member_pidx.contains(&i)
                            && self
                                .dispatch
                                .find(presenter.identity)
                                .is_some_and(|state| !state.retiring)
                    });
                    // Item 1: a swap that starts a transition keeps the outgoing
                    // producer alive for the reveal. Instead of replacing it in
                    // place, the group's producer goes on a NEW domain (the push
                    // path below); the old domain/fanout keeps decoding and the
                    // presenter stays attached as its consumer until the reveal
                    // finishes (release_transition_old then retires it). Without
                    // a transition the in-place replace below is unchanged: the
                    // old reader is closed async off the command path.
                    let target_domain_idx = if only_members && !hold_old {
                        let fanout = groups[gi].fanout.take().unwrap();
                        drop(self.domains[old_domain_idx].fanout.replace(fanout));
                        let producer = groups[gi].producer.take().unwrap();
                        let mut old_reader = std::mem::replace(
                            &mut self.domains[old_domain_idx].producer,
                            producer,
                        )
                        .source;
                        // MF reader teardown (flush wait, decoder release: ~45 ms) stays
                        // off the command path — closed in the background, reaped by the loop.
                        let _ = old_reader.begin_close();
                        self.retired_readers.push(old_reader);
                        if swap_debug {
                            eprintln!(
                                "swap_t: retired readers pending {}",
                                self.retired_readers.len()
                            );
                        }
                        // IDXGIDevice3::Trim (~16 ms) is deferred: the loop runs it once the
                        // transition reveal is over instead of on the command path.
                        self.shared.trim_requested.store(true, Ordering::Release);
                        let assignment = groups[gi].assignment.clone();
                        let sw_attempted = groups[gi].sw_attempted;
                        let effective_rate = groups[gi].effective_rate;
                        let dom = &mut self.domains[old_domain_idx];
                        dom.assignment = assignment;
                        dom.effective_rate = effective_rate;
                        dom.running = false;
                        dom.sw_fallback_attempted = sw_attempted;
                        dom.post_warmup_trimmed = false;
                        old_domain_idx
                    } else {
                        let lease = self.domains[old_domain_idx].lease;
                        self.domains.push(DomainState {
                            lease,
                            native: Some(prepared[mi].native_domain.clone()),
                            assignment: groups[gi].assignment.clone(),
                            effective_rate: groups[gi].effective_rate,
                            producer: groups[gi].producer.take().unwrap(),
                            fanout: groups[gi].fanout.take(),
                            running: false,
                            retiring: false,
                            closed: false,
                            quarantined: false,
                            removed: false,
                            retirement_end: 0,
                            failure: String::new(),
                            closed_reads: 0,
                            closed_decoded: 0,
                            closed_high_water: 0,
                            sw_fallback_attempted: groups[gi].sw_attempted,
                            post_warmup_trimmed: false,
                        });
                        self.domains.len() - 1
                    };
                    group_domain[gi] = Some(target_domain_idx);
                }
                let Some(target_domain_idx) = group_domain[gi] else {
                    outcome = Err(Error::new("swap group domain"));
                    break 'groups;
                };

                let old_identity = self.presenters[p_idx].identity;
                let new_identity = {
                    let Some(fanout) = self.domains[target_domain_idx].fanout.as_ref() else {
                        outcome = Err(Error::new("swap fanout missing"));
                        break 'groups;
                    };
                    let token = fanout.token();
                    let mut identity = old_identity;
                    identity.producer = token.producer;
                    identity
                };
                // A swap arriving while the previous reveal still runs supersedes
                // that reveal's hold: release it first (detach; begin_empty's live
                // check keeps the domain if this presenter still sits on it, and the
                // hold block below re-holds it when it is this swap's outgoing).
                if self.presenters[p_idx].transition_old_domain.is_some() {
                    self.release_transition_old(p_idx);
                }
                if old_domain_idx != target_domain_idx && !hold_old {
                    if let Some(old_fanout) = self.domains[old_domain_idx].fanout.as_mut() {
                        let _ = old_fanout.detach(old_identity);
                    }
                }
                // Item 1: with the outgoing producer held for the reveal, the
                // presenter stays attached to the old fanout as a consumer (reads
                // keep flowing; service_transitions blits its latest frame into
                // the prev texture). release_transition_old detaches it at finish.
                if hold_old && old_domain_idx != target_domain_idx {
                    self.presenters[p_idx].transition_old_domain = Some(old_domain_idx);
                    self.presenters[p_idx].transition_old_identity = Some(old_identity);
                    self.presenters[p_idx].transition_old_format =
                        Some(self.domains[old_domain_idx].producer.format.clone());
                    self.presenters[p_idx].transition_old_seq = 0;
                    if !self.held_reveal_domains.contains(&old_domain_idx) {
                        self.held_reveal_domains.push(old_domain_idx);
                    }
                    if let Some(old_fanout) = self.domains[old_domain_idx].fanout.as_mut() {
                        let _ = old_fanout.state(old_identity, true, false);
                    }
                }
                let compatibility = self.domains[target_domain_idx]
                    .fanout
                    .as_ref()
                    .map(|fanout| fanout.compatibility().clone());
                let attached = match (self.domains[target_domain_idx].fanout.as_mut(), compatibility)
                {
                    (Some(fanout), Some(compatibility)) => {
                        fanout.attach(new_identity, &compatibility)
                    }
                    _ => false,
                };
                if !attached {
                    outcome = Err(Error::new("swap producer membership"));
                    break 'groups;
                }

                let presenter = &mut self.presenters[p_idx];
                presenter.domain = target_domain_idx;
                presenter.identity = new_identity;
                presenter.current = None;
                presenter.gpu_key = None;
                presenter.complete = None;
                presenter.demand.cancel();
                presenter.previously_active = false;
                presenter.first = true;
                presenter.first_after_loop = false;
                presenter.rendered = false;
                presenter.next_cap_due_ticks = 0;
                presenter.fit = fit;
                presenter.width = prepared[mi].format.width;
                presenter.height = prepared[mi].format.height;
                presenter.transition_last_sample = None;
                presenter.transition_complete = None;
                presenter.transition_next_tick = 0;
                if let Some(state) = self.dispatch.find_mut(old_identity) {
                    state.identity = new_identity;
                    state.pending = false;
                    state.gpu_pending = false;
                    state.due = None;
                    state.retry_at = None;
                }
                if presenter
                    .output
                    .admission
                    .read(false, None)
                    .effective(litewall_core::now_us())
                    != 0
                {
                    if let Some(native) = presenter.native.as_mut() {
                        native.clear_transition_state();
                    }
                    self.release_transition_old(p_idx);
                }
                if swap_debug {
                    eprintln!("swap_t: item p{p_idx} {}ms", ti.elapsed().as_millis());
                }
            }
        }
        self.reconcile_audio_domain();
        self.sync_shared_hardware_state();
        self.update_info();
        *self.shared.swap_result.lock().unwrap() = outcome;
        self.shared.swap_done.set();
        SWAP_DONE_TICKS.store(now_ticks(), Ordering::Relaxed);
        if swap_debug {
            eprintln!("swap_t: total {}ms", swap_t0.elapsed().as_millis());
        }
    }

    pub(crate) fn service_retired_readers(&mut self) {
        let mut index = 0;
        while index < self.retired_readers.len() {
            let reader = &mut self.retired_readers[index];
            if reader.closed {
                self.retired_readers.swap_remove(index);
                if std::env::var_os("RW_DEBUG").is_some() {
                    eprintln!("swap_t: retired reader reaped, pending {}", self.retired_readers.len());
                }
                continue;
            }
            if reader.flushing {
                let flushed = reader.callback.as_ref().is_some_and(|callback| unsafe {
                    WaitForSingleObject(callback.flushed.get(), 0) == WAIT_OBJECT_0
                });
                if flushed {
                    reader.finish_close();
                }
            }
            index += 1;
        }
    }

    /// Releases the outgoing producer held for a reveal (item 1): detach the reveal
    /// consumer from the old fanout, drop the held domain from the reveal hold list,
    /// and retire the old domain via `begin_empty` (its reader then closes through
    /// the normal retire path). Called when the transition finishes or is cleared.
    pub(crate) fn release_transition_old(&mut self, p_idx: usize) {
        let Some(old_domain) = self.presenters[p_idx].transition_old_domain.take() else {
            return;
        };
        let old_identity = self.presenters[p_idx].transition_old_identity.take();
        self.presenters[p_idx].transition_old_format = None;
        self.presenters[p_idx].transition_old_seq = 0;
        if let Some(old_identity) = old_identity {
            if let Some(fanout) = self.domains[old_domain].fanout.as_mut() {
                let _ = fanout.detach_reveal(old_identity);
                let _ = fanout.detach(old_identity);
            }
        }
        // The presenter has moved to the incoming domain. The old domain may still
        // serve other presenters that were NOT part of this swap (shared decoder):
        // begin_empty's live check decides — retiring here only when nothing live
        // remains (or when this presenter's reveal was the last consumer).
        let still_held = self
            .presenters
            .iter()
            .any(|presenter| presenter.transition_old_domain == Some(old_domain));
        if !still_held {
            // Last presenter released: drop the hold guard, then retire the domain.
            self.held_reveal_domains.retain(|d| *d != old_domain);
            self.begin_empty(old_domain);
        }
        if std::env::var_os("RW_DEBUG").is_some() {
            eprintln!(
                "swap_t: reveal hold released p{p_idx} old_domain {old_domain} still_held={still_held}"
            );
        }
    }

    /// Blits the held outgoing producer's latest frame into the presenter's prev
    /// texture (item 1), so the unrevealed side of the reveal keeps playing.
    /// Returns true when a new outgoing frame was blitted.
    pub(crate) fn blit_transition_old(&mut self, p_idx: usize) -> bool {
        let Some(old_domain) = self.presenters[p_idx].transition_old_domain else {
            return false;
        };
        if old_domain >= self.domains.len() {
            return false;
        }
        let Some(old_fmt) = self.presenters[p_idx].transition_old_format.clone() else {
            return false;
        };
        let Some(frame) = self.domains[old_domain]
            .fanout
            .as_ref()
            .and_then(|fanout| fanout.latest())
        else {
            return false;
        };
        if frame.sequence == self.presenters[p_idx].transition_old_seq
            && self.presenters[p_idx].transition_old_seq != 0
        {
            return false;
        }
        let presents = self.presenters[p_idx].presents as u32;
        let Some(native) = self.presenters[p_idx].native.as_mut() else {
            return false;
        };
        let result = match &frame.payload {
            SamplePayload::Media(sample) => native.blit_outgoing_sample(
                sample,
                old_fmt.width,
                old_fmt.height,
                old_fmt.is_bgra,
                old_fmt.is_sw_nv12,
                presents,
            ),
            SamplePayload::Bgra {
                pixels,
                width,
                height,
            } => native.blit_outgoing_bgra(
                pixels,
                *width,
                *height,
                (*width as usize) * 4,
                presents,
                old_fmt.is_bgra,
            ),
        };
        match result {
            Ok(()) => {
                self.presenters[p_idx].transition_old_seq = frame.sequence;
                true
            }
            Err(_) => false,
        }
    }

    fn probe_occluded_presenters(&mut self, expiry_deadline: &mut i64) {
        let mut any_blocked = false;
        let now = now_ticks();
        let multi = self.shared.bindings().len() > 1;
        for index in 0..self.presenters.len() {
            if self.presenters[index].retired || !self.presenters[index].output.presentation_blocked()
            {
                continue;
            }
            let gates = self.presenters[index]
                .output
                .admission
                .read(false, None)
                .effective(litewall_core::now_us());
            if gates != 0 {
                any_blocked = true;
                continue;
            }
            let next_at = self.presenters[index]
                .last_occlusion_probe
                .saturating_add(OCCLUSION_PROBE_TICKS);
            if now < next_at {
                *expiry_deadline = (*expiry_deadline).min(next_at);
                any_blocked = true;
                continue;
            }
            self.presenters[index].last_occlusion_probe = now;
            let result = self.presenters[index]
                .native
                .as_ref()
                .map(|native| native.test_occlusion())
                .unwrap_or(0);
            if result == 0 {
                self.presenters[index]
                    .output
                    .set_presentation_blocked(false);
            } else if result == DXGI_STATUS_OCCLUDED_HR {
                *expiry_deadline = (*expiry_deadline).min(now.saturating_add(OCCLUSION_PROBE_TICKS));
                any_blocked = true;
            } else if let Err(error) = check_hr(result, "occlusion Present1") {
                let domain_index = self.presenters[index].domain;
                let removed = self.domains[domain_index]
                    .native
                    .as_ref()
                    .is_some_and(|native| unsafe { native.device.GetDeviceRemovedReason() }.is_err());
                let reason = capability::describe(&error);
                if removed || !multi {
                    self.fail_domain(domain_index, &reason, false);
                } else {
                    self.shared.output_errors.lock().unwrap().insert(
                        self.presenters[index].output.identity.id,
                        (self.presenters[index].output.identity, reason),
                    );
                    self.retire_presenter(index, true);
                }
            }
        }
        if !any_blocked {
            self.shared
                .presentation_blocked_hint
                .store(false, Ordering::Release);
        }
    }

    fn update_presenter_admissions(&mut self, expiry_deadline: &mut i64) {
        for index in 0..self.presenters.len() {
            if self.presenters[index]
                .control
                .remove
                .swap(false, Ordering::Relaxed)
            {
                self.retire_presenter(index, false);
            }
            let identity = self.presenters[index].identity;
            let output = self.presenters[index].output.clone();
            let record = output.admission.read(true, None);
            let policy = policy::Policy::new(record.effective(litewall_core::now_us()));
            let retiring = self
                .dispatch
                .find(identity)
                .is_some_and(|state| state.retiring);
            let prime = litewall_core::adaptive::allow_preunlock_prime(
                policy.gates,
                self.presenters[index].presents,
                retiring,
                output.presentation_blocked(),
            );
            let eligible =
                (policy.eligible() || prime) && !retiring && !output.presentation_blocked();
            self.presenters[index].preunlock_priming = prime && !policy.eligible();
            if record.lease.positive {
                *expiry_deadline = (*expiry_deadline).min(record.lease.expires_at * 10);
            }
            {
                let state = self.dispatch.find_mut(identity);
                if let Some(state) = state {
                    state.eligible = eligible;
                }
            }
            let record_revision = record.revision;
            let mut applied = record.clone();
            applied.gates = policy.gates;
            output.admission.acknowledge(applied);
            if self.presenters[index].traced_revision != record_revision {
                self.presenters[index].traced_revision = record_revision;
                self.shared.gate_acks.fetch_add(1, Ordering::Relaxed);
                self.shared
                    .trace
                    .record(OwnerKind::Ack, record_revision, policy.gates);
            }
            self.shared.ack.set();
            if retiring {
                let domain_index = self.presenters[index].domain;
                match self.release_gpu(index) {
                    Ok(true) => {
                        self.presenters[index].native = None;
                        let identity = self.presenters[index].identity;
                        if let Some(fanout) = self.domains[domain_index].fanout.as_mut() {
                            let _ = fanout.erase(identity);
                        }
                        self.presenters[index].retired = true;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        let reason = capability::describe(&error);
                        self.fail_domain(domain_index, &reason, false);
                    }
                }
                continue;
            }
            let domain_index = self.presenters[index].domain;
            let waiting = self
                .dispatch
                .find(identity)
                .map(|state| state.capacity_waiting && !state.capacity_ready)
                .unwrap_or(false);
            let demand_identity = identity;
            if let Some(fanout) = self.domains[domain_index].fanout.as_mut() {
                let _ = fanout.state(demand_identity, eligible, waiting);
            }
            if !eligible {
                if self.presenters[index].current.is_some() {
                    let _ = self.release_gpu(index);
                }
                self.presenters[index].output.set_last_useful_present_us(0);
                self.presenters[index].first = true;
                self.presenters[index].demand.cancel();
                self.presenters[index].rendered = false;
                self.presenters[index].previously_active = false;
                self.presenters[index].next_cap_due_ticks = 0;
                if let Some(state) = self.dispatch.find_mut(identity) {
                    state.due = None;
                    state.retry_at = None;
                }
                continue;
            }
            if !self.presenters[index].previously_active {
                self.shared.admissions.fetch_add(1, Ordering::Relaxed);
                self.presenters[index].previous_present_us = 0;
                self.presenters[index].first_after_loop = false;
                self.presenters[index].submitted_at = now_ticks();
            }
            self.presenters[index].previously_active = true;
        }
    }

    fn update_domain_resume(&mut self) {
        for index in 0..self.domains.len() {
            if self.domains[index].retiring {
                continue;
            }
            let useful = self.domains[index]
                .fanout
                .as_ref()
                .is_some_and(|fanout| fanout.useful());
            if useful && !self.domains[index].running {
                self.domains[index].producer.timeline.resume();
                let latest_pts = self.domains[index]
                    .fanout
                    .as_ref()
                    .and_then(|fanout| fanout.latest())
                    .map(|frame| frame.pts);
                if let Some(pts) = latest_pts {
                    if let Ok(due) = self.domains[index]
                        .producer
                        .timeline
                        .deadline(pts, now_ticks())
                    {
                        if let Some(fanout) = self.domains[index].fanout.as_mut() {
                            fanout.rebase(due);
                        }
                    }
                }
                for presenter in &mut self.presenters {
                    if presenter.domain == index && !presenter.retired {
                        presenter.previous_present_us = 0;
                        presenter.first_after_loop = false;
                    }
                }
            }
            self.domains[index].running = useful;
        }
    }

    fn schedule_presenters(&mut self, content_deadline: &mut i64) {
        for index in 0..self.presenters.len() {
            if self.presenters[index].retired {
                continue;
            }
            let identity = self.presenters[index].identity;
            let eligible = self
                .dispatch
                .find(identity)
                .is_some_and(|state| state.eligible);
            if !eligible {
                continue;
            }
            let domain_index = self.presenters[index].domain;
            let (fallback_period, mut waiting) = {
                let format = &self.domains[domain_index].producer.format;
                let fallback = if format.rate == 0 {
                    10_000_000
                } else {
                    10_000_000i64 * i64::from(format.denominator) / i64::from(format.rate)
                };
                let waiting = self
                    .dispatch
                    .find(identity)
                    .map(|state| state.capacity_waiting && !state.capacity_ready)
                    .unwrap_or(false);
                let period = self.domains[domain_index].producer.timeline.scale(
                    self.domains[domain_index]
                        .fanout
                        .as_ref()
                        .map(|fanout| fanout.latest_duration(fallback))
                        .unwrap_or(fallback),
                );
                (period, waiting)
            };
            let fallback_period = match fallback_period {
                Ok(period) => period,
                Err(error) => {
                    let reason = capability::describe(&error);
                    self.fail_domain(domain_index, &reason, false);
                    continue;
                }
            };
            if let Some(state) = self.dispatch.find_mut(identity) {
                if state.capacity_ready {
                    state.capacity_waiting = false;
                }
                waiting = state.capacity_waiting && !state.capacity_ready;
            }
            if let Some(fanout) = self.domains[domain_index].fanout.as_mut() {
                let _ = fanout.offer(identity, now_ticks(), fallback_period);
            }
            let future = self.domains[domain_index]
                .fanout
                .as_mut()
                .and_then(|fanout| fanout.pending(identity));
            if let Some(state) = self.dispatch.find_mut(identity) {
                state.pending = future.is_some();
            }
            let Some(future) = future else {
                self.presenters[index].demand.cancel();
                if let Some(state) = self.dispatch.find_mut(identity) {
                    state.due = None;
                }
                continue;
            };
            if waiting {
                self.presenters[index].demand.cancel();
                if let Some(state) = self.dispatch.find_mut(identity) {
                    state.due = None;
                }
                continue;
            }
            let period = match self.domains[domain_index]
                .producer
                .timeline
                .scale(future.duration)
            {
                Ok(period) => period,
                Err(error) => {
                    let reason = capability::describe(&error);
                    self.fail_domain(domain_index, &reason, false);
                    continue;
                }
            };
            self.presenters[index].demand.due = Some(future.due());
            self.presenters[index].demand.token = self.domains[domain_index].producer.generations;
            if let Some(state) = self.dispatch.find_mut(identity) {
                state.due = self.presenters[index].demand.due;
            }
            self.shared.counters.loop_underruns.store(
                self.domains[domain_index].producer.timeline.underruns,
                Ordering::Relaxed,
            );
            let at = now_ticks();
            let due = match self.dispatch.find(identity).and_then(|state| state.due) {
                Some(due) => due,
                None => continue,
            };
            if at - due > period {
                self.shared.counters.stale.fetch_add(1, Ordering::Relaxed);
                if let Some(fanout) = self.domains[domain_index].fanout.as_mut() {
                    let _ = fanout.drop(identity);
                }
                if let Some(state) = self.dispatch.find_mut(identity) {
                    state.pending = false;
                    state.due = None;
                }
                self.presenters[index].demand.cancel();
                self.presenters[index].rendered = false;
                continue;
            }
            if let Some(retry) = self
                .dispatch
                .find(identity)
                .and_then(|state| state.retry_at)
            {
                if retry > at {
                    *content_deadline = (*content_deadline).min(retry);
                    continue;
                }
            }
            if let Some(state) = self.dispatch.find_mut(identity) {
                state.retry_at = None;
            }
            if due > at {
                *content_deadline = (*content_deadline).min(due);
                continue;
            }
            if !self.presenters[index].rendered {
                match self.release_gpu(index) {
                    Ok(true) => {}
                    Ok(false) => {
                        if now_ticks() - self.presenters[index].submitted_at >= 30_000_000 {
                            let reason =
                                capability::describe(&Error::new("active GPU completion watchdog"));
                            self.fail_domain(domain_index, &reason, false);
                            continue;
                        }
                        let retry_delay = (period / 4).clamp(10_000, 40_000);
                        if let Some(state) = self.dispatch.find_mut(identity) {
                            state.retry_at = Some(at + retry_delay);
                        }
                        *content_deadline = (*content_deadline).min(at + retry_delay);
                        continue;
                    }
                    Err(error) => {
                        let reason = capability::describe(&error);
                        self.fail_domain(domain_index, &reason, false);
                        continue;
                    }
                }
            }
        }
    }

    fn probe_capacity(&mut self) {
        let now = now_ticks();
        let mut failed = Vec::new();
        let mut retire = Vec::new();
        {
            let presenters = &self.presenters;
            self.dispatch.probe_due(now, |identity| {
                let Some(presenter) = presenters
                    .iter()
                    .find(|presenter| presenter.identity == *identity)
                else {
                    return false;
                };
                let Some(native) = &presenter.native else {
                    return false;
                };
                let Some(capacity) = native.capacity.as_ref() else {
                    return true;
                };
                let outcome = unsafe { WaitForSingleObject(capacity.get(), 0) };
                if outcome != WAIT_OBJECT_0 && outcome != WAIT_TIMEOUT {
                    failed.push(presenter.domain);
                    return false;
                }
                outcome == WAIT_OBJECT_0
            });
        }
        for domain in failed {
            let removed = self.domains[domain]
                .native
                .as_ref()
                .map(|native| unsafe { native.device.GetDeviceRemovedReason() }.is_err())
                .unwrap_or(false);
            if removed {
                self.fail_domain(domain, "capacity handle failure", false);
            } else {
                retire.push(domain);
            }
        }
        if !retire.is_empty() {
            for index in 0..self.presenters.len() {
                if !self.presenters[index].retired
                    && retire.contains(&self.presenters[index].domain)
                {
                    self.retire_presenter(index, true);
                }
            }
        }
    }

    pub(crate) fn release_gpu(&mut self, index: usize) -> Result<bool> {
        if self.presenters[index].current.is_none() {
            return Ok(true);
        }
        let domain_index = self.presenters[index].domain;
        let current = self.presenters[index].current.clone().unwrap();
        let removed = self.domains[domain_index].removed;
        if !removed {
            let Some(native) = &self.domains[domain_index].native else {
                return Ok(true);
            };
            if !native.complete(self.presenters[index].complete.as_ref())? {
                return Ok(false);
            }
        }
        let identity = self.presenters[index].identity;
        let gpu_key = self.presenters[index].gpu_key.take().unwrap_or(identity);
        if !self.domains[domain_index]
            .fanout
            .as_mut()
            .is_some_and(|fanout| fanout.complete(gpu_key, current.sequence))
        {
            return Err(Error::new("matching shared GPU use completion"));
        }
        self.presenters[index].current = None;
        self.presenters[index].complete = None;
        let _ = self.dispatch.completed(identity);
        Ok(true)
    }

    pub(crate) fn retire_presenter(&mut self, index: usize, notify: bool) {
        if index >= self.presenters.len() || self.presenters[index].retired {
            return;
        }
        let identity = self.presenters[index].identity;
        let domain_index = self.presenters[index].domain;
        if let Some(fanout) = self.domains[domain_index].fanout.as_mut() {
            let _ = fanout.detach(identity);
        }
        let _ = self.dispatch.retire(identity, false);
        // A transition still running holds the old video: nobody else lets go of it now.
        self.release_transition_old(index);
        self.presenters[index]
            .control
            .alive
            .store(false, Ordering::Relaxed);
        self.presenters[index].demand.cancel();
        self.presenters[index].rendered = false;
        self.presenters[index].output.admission.close();
        if notify {
            self.shared
                .post(VIDEO_FAILED_MESSAGE, &self.presenters[index].output);
        }
    }

    pub(crate) fn fail_domain(&mut self, index: usize, reason: &str, recovery: bool) {
        if index >= self.domains.len() || self.domains[index].retiring {
            return;
        }
        let removed = self.domains[index]
            .native
            .as_ref()
            .map(|native| unsafe { native.device.GetDeviceRemovedReason() }.is_err())
            .unwrap_or(false);
        if !recovery
            && !removed
            && !self.domains[index].producer.format.is_software()
            && !self.domains[index].sw_fallback_attempted
            && matches!(self.domains[index].producer.media, DomainMedia::Video)
            && self.fallback_domain_to_software(index).is_ok()
        {
            return;
        }
        let message = if reason.is_empty() {
            "video could not start".to_string()
        } else {
            reason.to_string()
        };
        let described = capability::describe(&Error::new(&message));
        let lease = self.domains[index].lease;
        let mut targets = vec![index];
        if removed {
            for (candidate, domain) in self.domains.iter().enumerate() {
                if candidate != index && domain.lease == lease && !domain.retiring {
                    targets.push(candidate);
                }
            }
        }
        for target in &targets {
            let domain = &mut self.domains[*target];
            if domain.retiring {
                continue;
            }
            domain.failure = message.clone();
            domain.removed = removed;
            domain.retiring = true;
            domain.running = false;
            domain.retirement_end = now_ticks() + RETIREMENT_TICKS;
            let _ = domain.producer.source.begin_close();
        }
        if self.domains.len() == 1 {
            *self.shared.error.lock().unwrap() = described.clone();
            self.shared.device_error.store(removed, Ordering::Relaxed);
            self.shared
                .info
                .lock()
                .unwrap()
                .set("error", described);
        }
        let mut to_retire = Vec::new();
        {
            let mut errors = self.shared.output_errors.lock().unwrap();
            for (presenter_index, presenter) in self.presenters.iter().enumerate() {
                if targets.contains(&presenter.domain) && !presenter.retired {
                    presenter.output.set_device_invalidated(removed || recovery);
                    let identity = presenter.output.identity;
                    errors.insert(identity.id, (identity, message.clone()));
                    to_retire.push((presenter_index, presenter.output.clone()));
                }
            }
        }
        for (presenter_index, _) in &to_retire {
            self.retire_presenter(*presenter_index, false);
        }
        for (_, output) in &to_retire {
            self.shared.post(VIDEO_FAILED_MESSAGE, output);
        }
        self.reconcile_audio_domain();
    }

    fn begin_empty(&mut self, index: usize) {
        if index >= self.domains.len() || self.domains[index].retiring || self.domains[index].closed
        {
            return;
        }
        // Item 1: a domain held as the outgoing side of a reveal is not empty yet —
        // its presenter (now on the incoming domain) still consumes it. The hold is
        // released by release_transition_old at finish_transition time.
        if self.held_reveal_domains.contains(&index) {
            return;
        }
        let live = self.presenters.iter().any(|presenter| {
            presenter.domain == index
                && !presenter.retired
                && self
                    .dispatch
                    .find(presenter.identity)
                    .is_some_and(|state| !state.retiring)
        });
        if live {
            return;
        }
        let domain = &mut self.domains[index];
        domain.retiring = true;
        domain.running = false;
        domain.retirement_end = now_ticks() + RETIREMENT_TICKS;
        let _ = domain.producer.source.begin_close();
        if std::env::var_os("RW_DEBUG").is_some() {
            eprintln!("swap_t: begin_empty retiring domain {index}");
        }
        self.reconcile_audio_domain();
    }

    fn retire_progress(&mut self, index: usize) {
        if index >= self.domains.len()
            || !self.domains[index].retiring
            || self.domains[index].closed
            || self.domains[index].quarantined
        {
            return;
        }
        {
            let domain = &mut self.domains[index];
            if domain.producer.source.flushing {
                let flushed = domain
                    .producer
                    .source
                    .callback
                    .as_ref()
                    .is_some_and(|callback| {
                        (unsafe { WaitForSingleObject(callback.flushed.get(), 0) }) == WAIT_OBJECT_0
                    });
                if flushed {
                    domain.producer.source.finish_close();
                }
            }
        }
        let mut done = true;
        for presenter_index in 0..self.presenters.len() {
            if self.presenters[presenter_index].domain != index {
                continue;
            }
            match self.release_gpu(presenter_index) {
                Ok(true) => {
                    self.presenters[presenter_index].native = None;
                    let identity = self.presenters[presenter_index].identity;
                    if let Some(fanout) = self.domains[index].fanout.as_mut() {
                        let _ = fanout.erase(identity);
                    }
                    self.presenters[presenter_index].retired = true;
                }
                Ok(false) => done = false,
                Err(error) => {
                    let reason = capability::describe(&error);
                    let _ = reason;
                    self.domains[index].quarantined = true;
                    return;
                }
            }
        }
        if done && self.domains[index].producer.source.closed {
            let domain = &mut self.domains[index];
            if let Some(fanout) = &domain.fanout {
                domain.closed_reads = fanout.reads();
                domain.closed_decoded = fanout.decoded();
                domain.closed_high_water = fanout.high_water();
            }
            domain.fanout = None;
            domain.native = None;
            domain.closed = true;
            if std::env::var_os("RW_DEBUG").is_some() {
                eprintln!("swap_t: domain {index} closed after retire");
            }
            let lease = domain.lease;
            let last = !self
                .domains
                .iter()
                .any(|other| other.lease == lease && !other.closed);
            if last {
                let _ = self.ledger.retire(lease);
                let _ = self.ledger.release(lease);
            }
            // Status must reflect the closed domain (decoder_count back to 1)
            // without waiting for the next swap/settings write.
            self.update_info();
            return;
        }
        if now_ticks() >= self.domains[index].retirement_end {
            let mut quarantined_reader = false;
            {
                let domain = &mut self.domains[index];
                if !domain.quarantined {
                    domain.quarantined = true;
                    if std::env::var_os("RW_DEBUG").is_some() {
                        eprintln!(
                            "swap_t: domain {index} QUARANTINED pending={} flushing={} closed={}",
                            domain.producer.source.pending,
                            domain.producer.source.flushing,
                            domain.producer.source.closed
                        );
                    }
                }
                // The flush past its deadline means an outstanding async read is
                // wedged behind a detached consumer. Leave the reader with Media
                // Foundation instead of releasing it while that operation owns it.
                if domain.producer.source.flushing && !domain.producer.source.closed {
                    domain.producer.source.quarantine();
                    quarantined_reader = true;
                }
            }
            if quarantined_reader {
                eprintln!("swap_t: domain {index} reader quarantined after flush timeout");
                self.update_info();
            }
        }
    }

    fn notify_retirements(&mut self) {
        let controls = self.shared.bindings();
        for control in &controls {
            if !control.retired.load(Ordering::Relaxed)
                || control.retirement_notified.load(Ordering::Relaxed)
            {
                continue;
            }
            let mut safe = true;
            for presenter in &self.presenters {
                if !Arc::ptr_eq(&presenter.control, control) {
                    continue;
                }
                let domain = &self.domains[presenter.domain];
                if !presenter.retired || (domain.retiring && !domain.closed) {
                    safe = false;
                }
            }
            if !control.installed.load(Ordering::Relaxed) {
                for domain in &self.domains {
                    if domain.lease.device.generation == control.binding.output.generations.graphics
                        && (control.binding.expected_adapter == 0
                            || domain.lease.physical == control.binding.expected_adapter)
                        && domain.retiring
                        && !domain.closed
                    {
                        safe = false;
                    }
                }
            }
            if safe {
                self.shared
                    .settings
                    .lock()
                    .unwrap()
                    .outputs
                    .retain(|request| request.output != control.binding.output.identity);
                control.retirement_notified.store(true, Ordering::Relaxed);
                self.shared
                    .post(VIDEO_RETIRED_MESSAGE, &control.binding.output);
            }
        }
        let mut prune = Vec::new();
        for (index, presenter) in self.presenters.iter().enumerate() {
            if presenter.retired
                && presenter
                    .control
                    .retirement_notified
                    .load(Ordering::Relaxed)
                && self.domains[presenter.domain].closed
            {
                prune.push(index);
            }
        }
        for index in prune.into_iter().rev() {
            let identity = self.presenters[index].identity;
            let _ = self.dispatch.erase(identity);
            self.presenters.remove(index);
        }
    }

    fn set_timer_deadline(&mut self, deadline: i64) -> Result<()> {
        let desired = if deadline == i64::MAX {
            None
        } else {
            Some(deadline)
        };
        if desired == self.armed_due {
            return Ok(());
        }
        let Some(timer) = &self.timer else {
            return Ok(());
        };
        if self.armed_due.is_some() {
            unsafe {
                let _ = CancelWaitableTimer(timer.get());
            }
            self.shared
                .counters
                .frame_timer
                .store(false, Ordering::Relaxed);
            self.shared.timer_disarms.fetch_add(1, Ordering::Relaxed);
            self.shared.trace.record(
                OwnerKind::TimerDisarm,
                0,
                self.shared.first_output.admission.read(false, None).gates,
            );
        }
        self.armed_due = desired;
        if let Some(due) = desired {
            let delta = std::cmp::max(due - now_ticks(), 1);
            let due_time = -delta;
            hr(
                unsafe { SetWaitableTimer(timer.get(), &due_time, 0, None, None, false) },
                "content deadline",
            )?;
            self.shared
                .counters
                .frame_timer
                .store(true, Ordering::Relaxed);
            self.shared.timer_arms.fetch_add(1, Ordering::Relaxed);
            self.shared.trace.record(
                OwnerKind::TimerArm,
                0,
                self.shared.first_output.admission.read(false, None).gates,
            );
        }
        Ok(())
    }

    fn build_wait_set(&mut self, expiry_deadline: i64) -> Result<i64> {
        self.waits.clear();
        self.waits.add(
            self.shared.changed.get(),
            OwnerWake::Control,
            PresenterIdentity::default(),
        )?;
        if self.armed_due.is_some() {
            if let Some(timer) = &self.timer {
                self.waits
                    .add(timer.get(), OwnerWake::Timer, PresenterIdentity::default())?;
            }
        }
        let mut wake_at = expiry_deadline;
        let mut pending = false;
        let mut devices = BTreeSet::new();
        for index in 0..self.domains.len() {
            let domain = &self.domains[index];
            if domain.closed || domain.quarantined {
                continue;
            }
            let mut key = PresenterIdentity::default();
            key.adapter = domain.lease.device;
            if domain.retiring {
                if domain.producer.source.flushing {
                    if let Some(callback) = &domain.producer.source.callback {
                        self.waits
                            .add(callback.flushed.get(), OwnerWake::Flushed, key)?;
                    }
                }
                wake_at = wake_at.min(domain.retirement_end.min(now_ticks() + 333_333));
                continue;
            }
            if devices.insert(domain.lease.device.id) {
                if let Some(native) = &domain.native {
                    self.waits
                        .add(native.budget_event.get(), OwnerWake::Budget, key)?;
                }
            }
            if domain.producer.source.pending {
                if let Some(callback) = &domain.producer.source.callback {
                    self.waits
                        .add(callback.available.get(), OwnerWake::Decoded, key)?;
                }
                pending = true;
                if domain.fanout.as_ref().is_some_and(|fanout| fanout.useful()) {
                    wake_at = wake_at.min(domain.producer.pending_since + READ_TIMEOUT_TICKS);
                }
            }
        }
        self.shared
            .counters
            .read_pending
            .store(pending, Ordering::Relaxed);
        for index in 0..self.presenters.len() {
            if self.presenters[index].retired {
                continue;
            }
            let identity = self.presenters[index].identity;
            let waiting = self.dispatch.find(identity).is_some_and(|state| {
                state.eligible && state.capacity_waiting && !state.capacity_ready
            });
            if waiting {
                if let Some(cap) = self.presenters[index]
                    .native
                    .as_ref()
                    .and_then(|native| native.capacity.as_ref())
                {
                    self.waits.add(cap.get(), OwnerWake::Capacity, identity)?;
                }
            }
        }
        Ok(wake_at)
    }

    fn process_samples(&mut self) {
        for index in 0..self.domains.len() {
            if self.domains[index].retiring {
                continue;
            }
            let result = self.domains[index]
                .producer
                .source
                .callback
                .as_ref()
                .and_then(|callback| callback.take());
            let Some(result) = result else {
                continue;
            };
            let shared = self.shared.clone();
            let processed = crate::sample::process_sample(&shared, &mut self.domains[index], result);
            if let Err(error) = processed {
                let reason = capability::describe(&error);
                self.fail_domain(index, &reason, false);
            }
        }
    }

    fn request_reads(&mut self) {
        for index in 0..self.domains.len() {
            if self.domains[index].retiring {
                continue;
            }
            let lease = self.domains[index].lease;
            if !self.ledger.accepts(lease) {
                continue;
            }
            let mut looped = false;
            {
                let domain = &mut self.domains[index];
                let fallback = if domain.producer.format.rate == 0 {
                    10_000_000
                } else {
                    10_000_000i64 * i64::from(domain.producer.format.denominator)
                        / i64::from(domain.producer.format.rate)
                };
                let period = match domain.producer.timeline.scale(
                    domain
                        .fanout
                        .as_ref()
                        .map(|fanout| fanout.latest_duration(fallback))
                        .unwrap_or(fallback),
                ) {
                    Ok(period) => period,
                    Err(error) => {
                        let reason = capability::describe(&error);
                        self.fail_domain(index, &reason, false);
                        continue;
                    }
                };
                if let Some(fanout) = domain.fanout.as_mut() {
                    fanout.expire_latest(now_ticks(), period);
                }
                let latest = domain.fanout.as_ref().and_then(|fanout| fanout.latest());
                let useful = domain.fanout.as_ref().is_some_and(|fanout| fanout.useful());
                let wants = domain
                    .fanout
                    .as_ref()
                    .is_some_and(|fanout| fanout.wants_read());
                let is_video = matches!(domain.producer.media, DomainMedia::Video);
                let is_gif = matches!(domain.producer.media, DomainMedia::Gif { .. });
                if (is_video || is_gif)
                    && domain.producer.eos
                    && !domain.producer.source.pending
                    && useful
                    && wants
                    && latest
                        .as_ref()
                        .is_none_or(|frame| frame.due() <= now_ticks())
                {
                    if is_video {
                        if let Some(reader) = &domain.producer.source.reader {
                            let result = retry_mf_invalid_request(|| {
                                let mut position = propvariant_i64(0);
                                let hr_res = unsafe {
                                    reader.SetCurrentPosition(
                                        &windows::core::GUID::zeroed(),
                                        &position,
                                    )
                                };
                                unsafe {
                                    let _ = PropVariantClear(&mut position);
                                }
                                hr_res
                            });
                            if let Err(error) = result {
                                let reason = capability::describe(&Error::new(format!(
                                    "bounded loop seek HRESULT={}",
                                    error.code().0 as u32
                                )));
                                self.fail_domain(index, &reason, false);
                                continue;
                            }
                        }
                    }
                    let producer_identity = ResourceIdentity {
                        id: domain.producer.id,
                        generation: domain.producer.generations.media + 1,
                    };
                    if let Some(fanout) = domain.fanout.as_mut() {
                        for presenter in &self.presenters {
                            if presenter.domain == index && !presenter.retired {
                                let _ = fanout.drop(presenter.identity);
                            }
                        }
                    }
                    if let Err(error) = domain.producer.timeline.loop_() {
                        let reason = capability::describe(&error);
                        self.fail_domain(index, &reason, false);
                        continue;
                    }
                    domain.producer.generations.media += 1;
                    domain.producer.epoch += 1;
                    let epoch = domain.producer.epoch;
                    if !domain
                        .fanout
                        .as_mut()
                        .is_some_and(|fanout| fanout.advance(producer_identity, epoch))
                    {
                        let reason =
                            capability::describe(&Error::new("shared loop producer epoch"));
                        self.fail_domain(index, &reason, false);
                        continue;
                    }
                    self.shared.counters.loops.fetch_add(1, Ordering::Relaxed);
                    if is_video && self.audio_domain == Some(index) {
                        self.audio.notify_loop(0);
                    }
                    domain.producer.eos = false;
                    looped = true;
                }
            }
            if looped {
                let token = self.domains[index]
                    .fanout
                    .as_ref()
                    .map(|fanout| fanout.token())
                    .unwrap_or_default();
                for presenter in &mut self.presenters {
                    if presenter.domain == index && !presenter.retired {
                        let previous = presenter.identity;
                        presenter.identity.producer = token.producer;
                        presenter.demand.cancel();
                        presenter.first_after_loop = true;
                        if let Some(state) = self.dispatch.find_mut(previous) {
                            state.identity.producer = token.producer;
                            state.pending = false;
                            state.due = None;
                            state.retry_at = None;
                        }
                    }
                }
            }
            {
                let domain = &mut self.domains[index];
                if !domain.producer.eos
                    && !domain.producer.source.pending
                    && !self.shared.stop.load(Ordering::Relaxed)
                {
                    for presenter in &self.presenters {
                        if presenter.domain != index || presenter.retired {
                            continue;
                        }
                        let gates = presenter
                            .output
                            .admission
                            .read(true, None)
                            .effective(litewall_core::now_us());
                        let blocked = presenter.output.presentation_blocked();
                        let eligible = !blocked
                            && (gates == 0
                                || litewall_core::adaptive::allow_preunlock_prime(
                                    gates,
                                    presenter.presents,
                                    presenter.retired,
                                    blocked,
                                ));
                        if let Some(fanout) = domain.fanout.as_mut() {
                            let waiting = self
                                .dispatch
                                .find(presenter.identity)
                                .map(|state| state.capacity_waiting && !state.capacity_ready)
                                .unwrap_or(false);
                            let _ = fanout.state(presenter.identity, eligible, waiting);
                        }
                    }
                    let request = domain.fanout.as_mut().and_then(|fanout| fanout.request());
                    if let Some(token) = request {
                        let fmt_w = domain.producer.format.width;
                        let fmt_h = domain.producer.format.height;
                        match &mut domain.producer.media {
                            DomainMedia::Video => {
                                let accepted = domain
                                    .producer
                                    .source
                                    .callback
                                    .as_ref()
                                    .is_some_and(|callback| callback.request(token));
                                if !accepted {
                                    continue;
                                }
                                domain.producer.source.pending = true;
                                self.shared
                                    .counters
                                    .read_pending
                                    .store(true, Ordering::Relaxed);
                                domain.producer.pending_since = now_ticks();
                                self.shared.counters.reads.fetch_add(1, Ordering::Relaxed);
                                self.shared.counters.last_read_us.store(
                                    domain.producer.pending_since / 10,
                                    Ordering::Relaxed,
                                );
                                if let Some(reader) = &domain.producer.source.reader {
                                    let result = retry_mf_invalid_request(|| unsafe {
                                        reader.ReadSample(
                                            MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                                            0,
                                            None,
                                            None,
                                            None,
                                            None,
                                        )
                                    });
                                    if let Err(error) = result {
                                        let reason = capability::describe(&Error::new(format!(
                                            "request one shared sample HRESULT={}",
                                            error.code().0 as u32
                                        )));
                                        self.fail_domain(index, &reason, false);
                                        continue;
                                    }
                                }
                            }
                            DomainMedia::Gif {
                                frames,
                                delays_100ns,
                                index: frame_idx,
                                pts_cursor,
                                loop_index,
                            } => {
                                if !frames.is_empty() {
                                    let idx = *frame_idx;
                                    let pixels = frames[idx].clone();
                                    let delay = delays_100ns[idx].max(200_000);
                                    let pts = *pts_cursor;
                                    *pts_cursor = pts.saturating_add(delay);
                                    *frame_idx += 1;
                                    if *frame_idx >= frames.len() {
                                        *frame_idx = 0;
                                        *pts_cursor = 0;
                                        *loop_index += 1;
                                        domain.producer.eos = true;
                                    }
                                    let fanout_ok = domain
                                        .fanout
                                        .as_mut()
                                        .is_some_and(|f| f.callback(token));
                                    if fanout_ok
                                        && domain.producer.timeline.observe(pts, delay).is_ok()
                                    {
                                        if let Ok(due) =
                                            domain.producer.timeline.deadline(pts, now_ticks())
                                        {
                                            if let Some(f) = domain.fanout.as_mut() {
                                                let _ = f.publish(
                                                    token,
                                                    SamplePayload::Bgra {
                                                        pixels,
                                                        width: fmt_w,
                                                        height: fmt_h,
                                                    },
                                                    pts,
                                                    delay,
                                                    due,
                                                );
                                            }
                                            self.shared
                                                .counters
                                                .decoded
                                                .fetch_add(1, Ordering::Relaxed);
                                        }
                                    }
                                }
                            }
                            DomainMedia::Image {
                                pixels,
                                width,
                                height,
                                sent,
                            } => {
                                if !*sent {
                                    let buf = match pixels.clone() {
                                        Some(existing) => Some(existing),
                                        None => litewall_win::imaging::read_still(
                                            std::path::Path::new(&domain.assignment.path),
                                            7680,
                                            4320,
                                        )
                                        .ok()
                                        .map(|still| Arc::new(still.pixels)),
                                    };
                                    if let Some(buf) = buf {
                                        *sent = true;
                                        domain.producer.eos = true;
                                        let fanout_ok = domain
                                            .fanout
                                            .as_mut()
                                            .is_some_and(|f| f.callback(token));
                                        if fanout_ok {
                                            let due = now_ticks();
                                            let _ =
                                                domain.producer.timeline.observe(0, 10_000_000);
                                            if let Some(f) = domain.fanout.as_mut() {
                                                let _ = f.publish(
                                                    token,
                                                    SamplePayload::Bgra {
                                                        pixels: buf,
                                                        width: *width,
                                                        height: *height,
                                                    },
                                                    0,
                                                    10_000_000,
                                                    due,
                                                );
                                            }
                                            self.shared
                                                .counters
                                                .decoded
                                                .fetch_add(1, Ordering::Relaxed);
                                        }
                                    } else {
                                        domain.producer.eos = true;
                                    }
                                } else {
                                    domain.producer.eos = true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn update_info(&mut self) {
        let mut rows = Json::array();
        for presenter in &mut self.presenters {
            let mut row = Json::object();
            let pending = self.domains[presenter.domain]
                .fanout
                .as_mut()
                .and_then(|fanout| fanout.pending(presenter.identity));
            row.set("output_id", presenter.output.identity.id as f64)
                .set(
                    "adapter_id",
                    self.domains[presenter.domain].lease.device.id as f64,
                )
                .set(
                    "adapter_generation",
                    self.domains[presenter.domain].lease.device.generation as f64,
                )
                .set("incarnation", presenter.output.identity.incarnation as f64)
                .set(
                    "retiring",
                    self.dispatch
                        .find(presenter.identity)
                        .is_some_and(|state| state.retiring),
                )
                .set("presents", presenter.presents as f64)
                .set("width", f64::from(presenter.width))
                .set("height", f64::from(presenter.height))
                .set("gpu_retained", presenter.current.is_some())
                .set(
                    "pending_sequence",
                    pending
                        .as_ref()
                        .map(|frame| Json::Number(frame.sequence as f64))
                        .unwrap_or(Json::Null),
                )
                .set(
                    "visual_supported_mask",
                    presenter
                        .native
                        .as_ref()
                        .map(|native| f64::from(native.filter_mask))
                        .unwrap_or(0.0),
                )
                .set(
                    "visual_active_mask",
                    presenter
                        .native
                        .as_ref()
                        .map(|native| f64::from(native.active_filters))
                        .unwrap_or(0.0),
                )
                .set(
                    "present_backend",
                    presenter
                        .native
                        .as_ref()
                        .map(|native| native.backend.as_str())
                        .unwrap_or(""),
                )
                .set(
                    "swapchain_width",
                    presenter
                        .native
                        .as_ref()
                        .map(|native| f64::from(native.swap_width))
                        .unwrap_or(0.0),
                )
                .set(
                    "swapchain_height",
                    presenter
                        .native
                        .as_ref()
                        .map(|native| f64::from(native.swap_height))
                        .unwrap_or(0.0),
                );
            rows.push(row);
        }
        let mut domain_rows = Json::array();
        let mut reads = 0u64;
        let mut decoded = 0u64;
        let mut surfaces = 0usize;
        let mut high = 0usize;
        let mut live_domains = 0usize;
        // The REAL surface budget + consumer count, summed over live
        // fanouts. These used to be hardcoded (3 / 2) — which is why
        // every tier bench reported "surface_budget 3" no matter what
        // waiting-frames was set to. The setting itself was wired
        // correctly all along (set_surface_budget at fanout build and
        // in service_adaptive).
        let mut budget_total = 0usize;
        let mut consumer_total = 0usize;
        for domain in &mut self.domains {
            if domain.closed {
                reads += domain.closed_reads;
                decoded += domain.closed_decoded;
                high = high.max(domain.closed_high_water);
                let mut row = Json::object();
                row.set("id", domain.lease.device.id as f64)
                    .set("closed", true)
                    .set("failure", domain.failure.clone());
                domain_rows.push(row);
                continue;
            }
            if let Some(fanout) = domain.fanout.as_mut() {
                reads += fanout.reads();
                decoded += fanout.decoded();
                surfaces += fanout.surfaces();
                high = high.max(fanout.high_water());
                if !domain.retiring {
                    budget_total += fanout.surface_budget();
                    consumer_total += fanout.consumer_count();
                }
                if !domain.retiring {
                    live_domains += 1;
                }
                let mut row = Json::object();
                row.set("id", domain.lease.device.id as f64)
                    .set("generation", domain.lease.device.generation as f64)
                    .set("producer_id", domain.producer.id as f64)
                    .set("asset", domain.assignment.path.clone())
                    .set("physical_adapter", domain.lease.physical.to_string())
                    .set("retiring", domain.retiring)
                    .set("closed", domain.closed)
                    .set("quarantined", domain.quarantined)
                    .set("failure", domain.failure.clone())
                    .set("reads", fanout.reads() as f64)
                    .set("decoded", fanout.decoded() as f64)
                    .set("useful", fanout.useful())
                    .set("retained_frames", fanout.surfaces() as f64);
                domain_rows.push(row);
            }
        }
        let mut info = Json::object();
        info.set("presenters", rows)
            .set("domains", domain_rows)
            .set("producer_count", live_domains as f64)
            .set(
                "adapter_domain_count",
                self.domains
                    .iter()
                    .filter(|domain| !domain.closed && !domain.retiring)
                    .map(|domain| domain.lease.device.id)
                    .collect::<BTreeSet<_>>()
                    .len() as f64,
            )
            .set("quarantined_readers", QUARANTINED_READERS.load(Ordering::Relaxed) as f64)
            .set("producer_reads", reads as f64)
            .set("producer_decoded", decoded as f64)
            .set("retained_distinct_frames", surfaces as f64)
            .set("retained_frame_high_water", high as f64)
            .set("surface_budget", budget_total as f64)
            .set("consumer_budget", consumer_total as f64)
            .set("qos", self.qos.json());
        if let Some(domain) = self.domains.first() {
            info.set("format", domain.producer.format.json.clone());
            if !domain.retiring {
                if let Some(native) = &domain.native {
                    info.set("gpu_memory", native.gpu_memory());
                }
            }
            info.set("producer_epoch", domain.producer.epoch as f64);
            let mut timeline = Json::object();
            timeline
                .set(
                    "source_origin_pts",
                    domain.producer.timeline.source_origin_pts as f64,
                )
                .set("wall_epoch", domain.producer.timeline.wall_epoch as f64)
                .set(
                    "active_relative_anchor",
                    domain.producer.timeline.active_relative_anchor as f64,
                )
                .set("end_relative", domain.producer.timeline.end_relative as f64)
                .set("loop_underruns", domain.producer.timeline.underruns as f64)
                .set(
                    "rate",
                    f64::from(domain.producer.timeline.rate_milli) / 1000.0,
                );
            info.set("timeline", timeline);
        }
        let tier_label = litewall_core::adaptive::HardwareTier::from_u8(
            self.shared.detected_tier.load(Ordering::Acquire),
        )
        .map(|t| t.as_str())
        .unwrap_or("unknown");
        info.set("hardware_tier", tier_label)
            .set(
                "render_scale_pct",
                f64::from(self.adaptive.render_scale_pct),
            )
            .set(
                "adaptive_fps_cap",
                f64::from(self.adaptive.adaptive_fps_cap),
            )
            .set(
                "sw_decode_active",
                self.shared.sw_decode_active.load(Ordering::Relaxed),
            );
        info.set("output_id", self.shared.first_output.identity.id as f64)
            .set(
                "output_incarnation",
                self.shared.first_output.identity.incarnation as f64,
            )
            .set(
                "presenter_generation",
                self.shared.first_output.generations.host as f64,
            );
        *self.shared.info.lock().unwrap() = info;
    }
}
