//! HDR10 presentation (`LARP_HDR=1`): queries the host display's HDR luminance
//! via `IDXGIOutput6::GetDesc1` for `XDisplayTryEnableHdrMode` and configures
//! the swap chain color space (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
//!
//! The settings' `hdr`, `hdr_paper_white` and `hdr_peak_nits` rows (F10 and
//! `settings.ini`) ask for the same things as the variables. A variable
//! wins over its row, and that is decided in one place for all three:
//! `larp_hle::settings` gives the `ask_*` functions here the variable's
//! value where one is set, else the row's. What was asked is then taken
//! first for all three ([`hdr_wanted`], [`nits_wanted`]); the variable is
//! read here only with nothing asked (a value the settings do not take,
//! the old `DARNER_*` names).
//!
//! Ported from Darner (`host/hdr.rs`, GPL-3.0-or-later).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_OUTPUT_DESC1, IDXGIFactory1, IDXGIOutput6, IDXGISwapChain3,
};
use windows::core::Interface;

static HDR_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Changes are handed to the title at its render reset, then to DXGI at
/// presentation. A change arriving during a reset remains pending.
#[derive(Default)]
struct Revision {
    ready: AtomicBool,
    asked: AtomicU64,
    reset: AtomicU64,
    shown: AtomicU64,
}

impl Revision {
    fn start(&self) {
        self.ready.store(true, Ordering::Release);
    }
    fn change(&self) {
        // Startup options are consumed during the title's normal display
        // initialization. A reset there would rebuild resources that do
        // not exist yet. Only later edits need a render reset.
        if self.ready.load(Ordering::Acquire) {
            self.asked.fetch_add(1, Ordering::Release);
        }
    }
    fn pending(&self) -> bool {
        self.asked.load(Ordering::Acquire) != self.reset.load(Ordering::Acquire)
    }
    fn resetting(&self) {
        self.reset
            .store(self.asked.load(Ordering::Acquire), Ordering::Release);
    }
    fn present(&self) -> bool {
        let reset = self.reset.load(Ordering::Acquire);
        self.shown.swap(reset, Ordering::AcqRel) != reset
    }
}

static REVISION: Revision = Revision {
    ready: AtomicBool::new(false),
    asked: AtomicU64::new(0),
    reset: AtomicU64::new(0),
    shown: AtomicU64::new(0),
};

pub(crate) fn needs_reset() -> bool {
    REVISION.pending()
}
// HDR mode and peak are taken together. An edit after this snapshot stays
// pending and cannot switch DXGI ahead of the native renderer.
static TAKEN: AtomicU64 = AtomicU64::new(u64::MAX);

fn selection(taken: u64, asked: (u8, u32)) -> (u8, u32) {
    if taken == u64::MAX {
        asked
    } else {
        ((taken >> 32) as u8, taken as u32)
    }
}

pub(crate) fn resetting() {
    // Snapshot the revision first: an edit racing the following loads will
    // still request another reset, even if this reset already saw its value.
    REVISION.resetting();
    let hdr = HDR_ASKED.load(Ordering::Acquire);
    let peak = MAX_NITS_ASKED.load(Ordering::Acquire);
    TAKEN.store((u64::from(hdr) << 32) | u64::from(peak), Ordering::Release);
}
static NATIVE_HOOKED: AtomicBool = AtomicBool::new(false);

/// The checked native display enumerator has been hooked before startup.
pub fn native_hooked() {
    NATIVE_HOOKED.store(true, Ordering::Release);
}

/// The native output has consumed the startup settings. From here on,
/// menu edits request a reset; merely loading settings.ini never does.
pub fn native_initialized() {
    let hdr = HDR_ASKED.load(Ordering::Acquire);
    let peak = MAX_NITS_ASKED.load(Ordering::Acquire);
    TAKEN.store((u64::from(hdr) << 32) | u64::from(peak), Ordering::Release);
    REVISION.start();
}

pub fn live() -> bool {
    NATIVE_HOOKED.load(Ordering::Acquire) && crate::dlss::frame_reset_available()
}

pub fn status() -> String {
    if needs_reset() && live() {
        return "Waits for the title's frame reset.".to_owned();
    }
    if hdr_enabled() {
        if display_info().is_some() {
            "HDR10 requested; Windows HDR is available.".to_owned()
        } else {
            "HDR10 unavailable: enable HDR for this display in Windows.".to_owned()
        }
    } else {
        "SDR output.".to_owned()
    }
}

/// What the settings ask of HDR10 output: 0 nothing, 1 off, 2 on.
static HDR_ASKED: AtomicU8 = AtomicU8::new(0);
/// The paper white the settings ask for, as an `f32`'s bits; 0 nothing.
static PAPER_WHITE_ASKED: AtomicU32 = AtomicU32::new(0);
/// The peak luminance the settings ask for, as an `f32`'s bits; 0 nothing
/// (the display's own).
static MAX_NITS_ASKED: AtomicU32 = AtomicU32::new(0);

/// The settings' `hdr` row: on, off, or `None` for the layer's default
/// (the variable, else off). A changed choice requests a native frame reset
/// before the swap chain's colour space is refreshed.
pub fn ask_hdr(on: Option<bool>) {
    let asked = match on {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    if HDR_ASKED.swap(asked, Ordering::AcqRel) != asked {
        REVISION.change();
    }
}

/// The settings' `hdr_paper_white` row, in nits; `None` for the default
/// (the variable, else 150). Live: the composer reads it at every present.
pub fn ask_paper_white(nits: Option<f32>) {
    PAPER_WHITE_ASKED.store(asked_bits(nits, PAPER_WHITE_RANGE), Ordering::Relaxed);
}

/// The settings' `hdr_peak_nits` row: the peak luminance the title is told
/// the display has, which its own tone mapping aims at; `None` for the
/// display's own (the variable, else what DXGI reports). A changed choice
/// updates the title's display calibration at its native frame reset.
pub fn ask_max_nits(nits: Option<f32>) {
    let asked = asked_bits(nits, MAX_NITS_RANGE);
    if MAX_NITS_ASKED.swap(asked, Ordering::AcqRel) != asked {
        REVISION.change();
    }
}

const PAPER_WHITE_RANGE: (f32, f32) = (80.0, 500.0);
const MAX_NITS_RANGE: (f32, f32) = (200.0, 10_000.0);

/// A value asked for as kept in its atomic: within `range`, 0 for none or
/// one that is not a number.
fn asked_bits(nits: Option<f32>, range: (f32, f32)) -> u32 {
    match nits {
        Some(v) if v.is_finite() => v.clamp(range.0, range.1).to_bits(),
        _ => 0,
    }
}

/// What [`asked_bits`] kept.
fn asked_nits(bits: u32) -> Option<f32> {
    (bits != 0).then(|| f32::from_bits(bits))
}

/// A number of nits: what the settings ask (the variable's value where one
/// is set, else the row's), else the variable as read here, as
/// [`hdr_wanted`] decides on and off.
fn nits_wanted(asked: Option<f32>, env: Option<f32>) -> Option<f32> {
    asked.or(env)
}

/// The peak a `LARP_HDR_MAX_NITS` value gives: none for one that is not a
/// number, else the number within 200..=10000.
fn env_max_nits(value: Option<&str>) -> Option<f32> {
    value
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|n| n.clamp(MAX_NITS_RANGE.0, MAX_NITS_RANGE.1))
}

/// Whether HDR10 output is on: what the settings ask (0 nothing, 1 off,
/// 2 on), else the variable.
fn hdr_wanted(asked: u8, env_on: bool) -> bool {
    match asked {
        1 => false,
        2 => true,
        _ => env_on,
    }
}

/// Whether HDR10 output was opted in, by `LARP_HDR=1` or the settings'
/// `hdr` row.
pub fn hdr_enabled() -> bool {
    hdr_wanted(HDR_ASKED.load(Ordering::Relaxed), hdr_env_on())
}

fn hdr_env_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    let env_on = *ON.get_or_init(|| {
        std::env::var("LARP_HDR").is_ok_and(|v| asked_on(&v))
            || std::env::var("DARNER_HDR").is_ok_and(|v| asked_on(&v))
    });
    env_on
}

/// Whether a `LARP_HDR` value asks for HDR10: `1`, the spaces around it
/// left out (a cmd line's `set LARP_HDR=1 && ...` leaves `1 `, which kept
/// HDR off with nothing said), as `LARP_HDR_PAPER_WHITE` is read.
fn asked_on(value: &str) -> bool {
    value.trim() == "1"
}

#[cfg(test)]
mod tests {
    use super::{
        HDR_ASKED, MAX_NITS_RANGE, PAPER_WHITE_RANGE, ask_hdr, asked_bits, asked_nits, asked_on,
        env_max_nits, env_paper_white, hdr_wanted, nits_wanted,
    };
    use std::sync::atomic::Ordering;

    #[test]
    fn the_settings_row_has_the_last_word_on_hdr_and_nothing_asked_leaves_the_variable() {
        assert!(!hdr_wanted(0, false), "off by default");
        assert!(hdr_wanted(0, true));
        assert!(!hdr_wanted(1, true));
        assert!(hdr_wanted(2, false));
    }

    #[test]
    fn on_off_paper_white_and_peak_are_decided_the_same_way() {
        // What the settings ask goes first for each (they hand over the
        // variable's value where one is set), the variable read here last.
        assert_eq!(nits_wanted(Some(203.0), Some(150.0)), Some(203.0));
        assert_eq!(nits_wanted(None, Some(150.0)), Some(150.0));
        assert_eq!(nits_wanted(None, None), None);
        for (asked, env) in [
            (Some(true), false),
            (Some(false), true),
            (None, true),
            (None, false),
        ] {
            let code = match asked {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            };
            let nits = nits_wanted(
                asked.map(|on| if on { 1.0 } else { 0.0 }),
                Some(if env { 1.0 } else { 0.0 }),
            );
            assert_eq!(
                hdr_wanted(code, env),
                nits == Some(1.0),
                "asked {asked:?}, variable {env}"
            );
        }
    }

    #[test]
    fn the_peak_variable_is_a_number_within_its_range_or_nothing() {
        assert_eq!(env_max_nits(None), None);
        assert_eq!(env_max_nits(Some("bright")), None);
        assert_eq!(env_max_nits(Some("NaN")), None);
        assert_eq!(env_max_nits(Some(" 1450 ")), Some(1450.0));
        assert_eq!(env_max_nits(Some("50")), Some(200.0));
        assert_eq!(env_max_nits(Some("99999")), Some(10_000.0));
    }

    #[test]
    fn the_hdr_row_keeps_repeated_changes_for_the_next_native_reset() {
        ask_hdr(Some(true));
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 2);
        ask_hdr(Some(false));
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 1);
        ask_hdr(None);
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_value_asked_for_is_kept_within_its_range_and_none_is_none() {
        assert_eq!(asked_nits(asked_bits(None, PAPER_WHITE_RANGE)), None);
        assert_eq!(
            asked_nits(asked_bits(Some(f32::NAN), PAPER_WHITE_RANGE)),
            None
        );
        assert_eq!(
            asked_nits(asked_bits(Some(203.0), PAPER_WHITE_RANGE)),
            Some(203.0)
        );
        assert_eq!(
            asked_nits(asked_bits(Some(20.0), PAPER_WHITE_RANGE)),
            Some(80.0)
        );
        assert_eq!(
            asked_nits(asked_bits(Some(900.0), PAPER_WHITE_RANGE)),
            Some(500.0)
        );
        assert_eq!(
            asked_nits(asked_bits(Some(1500.0), MAX_NITS_RANGE)),
            Some(1500.0)
        );
        assert_eq!(
            asked_nits(asked_bits(Some(50.0), MAX_NITS_RANGE)),
            Some(200.0)
        );
        assert_eq!(
            asked_nits(asked_bits(Some(1e9), MAX_NITS_RANGE)),
            Some(10_000.0)
        );
    }

    #[test]
    fn the_paper_white_is_150_unless_the_variable_says_a_number() {
        assert_eq!(env_paper_white(None), 150.0);
        assert_eq!(env_paper_white(Some("abc")), 150.0);
        assert_eq!(env_paper_white(Some("NaN")), 150.0);
        assert_eq!(env_paper_white(Some(" 203 ")), 203.0);
        assert_eq!(env_paper_white(Some("50")), 80.0);
        assert_eq!(env_paper_white(Some("2000")), 500.0);
    }

    #[test]
    fn hdr_is_asked_for_by_1_with_spaces_around_it() {
        // `set LARP_HDR=1 && larp.exe ...` in cmd leaves `1 `.
        for v in ["1", "1 ", " 1", "\t1\r\n"] {
            assert!(asked_on(v), "{v:?} asks for HDR");
        }
        for v in ["", "0", " 0 ", "10", "on"] {
            assert!(!asked_on(v), "{v:?} does not");
        }
    }
}

/// Whether the swap chain is currently presenting in HDR10 (PQ / BT.2020).
pub fn hdr_active() -> bool {
    HDR_ACTIVE.load(Ordering::Relaxed)
}

/// The paper white a `LARP_HDR_PAPER_WHITE` value gives: 150 for none or
/// one that is not a number, else the number within 80..=500.
fn env_paper_white(value: Option<&str>) -> f32 {
    value
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(150.0)
        .clamp(PAPER_WHITE_RANGE.0, PAPER_WHITE_RANGE.1)
}

/// SDR UI paper white brightness in nits on an HDR10 output: the settings'
/// `hdr_paper_white` row, else `LARP_HDR_PAPER_WHITE` (80..=500), else 150.
pub fn paper_white() -> f32 {
    static NITS: OnceLock<f32> = OnceLock::new();
    let env = || {
        *NITS.get_or_init(|| {
            let value = std::env::var("LARP_HDR_PAPER_WHITE")
                .or_else(|_| std::env::var("DARNER_HDR_PAPER_WHITE"))
                .ok();
            env_paper_white(value.as_deref())
        })
    };
    asked_nits(PAPER_WHITE_ASKED.load(Ordering::Relaxed)).unwrap_or_else(env)
}

fn output_desc() -> Option<DXGI_OUTPUT_DESC1> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let adapter = factory.EnumAdapters1(0).ok()?;
        let output = adapter.EnumOutputs(0).ok()?;
        let output6: IDXGIOutput6 = output.cast().ok()?;
        output6.GetDesc1().ok()
    }
}

/// Host display HDR luminance `[min, max, max_full_frame]` in nits when
/// `LARP_HDR=1` and the Windows display is in HDR mode.
pub fn display_info() -> Option<[f32; 3]> {
    // Cache the physical display, not the user's choice or calibration. In
    // particular, a boot in SDR must not permanently cache a disabled result.
    let (hdr, peak) = selection(
        TAKEN.load(Ordering::Acquire),
        (
            HDR_ASKED.load(Ordering::Acquire),
            MAX_NITS_ASKED.load(Ordering::Acquire),
        ),
    );
    if !hdr_wanted(hdr, hdr_env_on()) {
        return None;
    }
    static INFO: OnceLock<Option<[f32; 3]>> = OnceLock::new();
    let native = *INFO.get_or_init(|| {
        let d = output_desc()?;
        if d.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
            return None;
        }
        let min = if d.MinLuminance.is_finite() && d.MinLuminance > 0.0 {
            d.MinLuminance
        } else {
            0.001
        };
        let max = if d.MaxLuminance.is_finite() && d.MaxLuminance > 100.0 {
            d.MaxLuminance
        } else {
            1000.0
        };
        let full = if d.MaxFullFrameLuminance.is_finite() && d.MaxFullFrameLuminance > 100.0 {
            d.MaxFullFrameLuminance
        } else {
            max
        };
        Some([min, max, full])
    });
    let env = std::env::var("LARP_HDR_MAX_NITS")
        .or_else(|_| std::env::var("DARNER_HDR_MAX_NITS"))
        .ok();
    let peak = nits_wanted(asked_nits(peak), env_max_nits(env.as_deref()));
    calibrated(native, peak)
}

fn calibrated(native: Option<[f32; 3]>, peak: Option<f32>) -> Option<[f32; 3]> {
    let [min, max, full] = native?;
    Some(match peak {
        Some(peak) => [min, peak, full.min(peak)],
        None => [min, max, full],
    })
}

/// The native reset has rebuilt the renderer. Update DXGI even if the
/// back-buffer size and format stayed the same.
pub(crate) fn refresh_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    if REVISION.present() {
        apply_swap_chain(swap_chain, format);
    }
}
/// Configures the swap chain color space for HDR10 when `LARP_HDR=1` is active
/// and the back buffer is 10-bit (`DXGI_FORMAT_R10G10B10A2_UNORM`).
pub(crate) fn apply_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    let want_hdr = display_info().is_some() && format == DXGI_FORMAT_R10G10B10A2_UNORM;
    let cs = if want_hdr {
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
    } else {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
    };
    let ok = unsafe { swap_chain.SetColorSpace1(cs) }.is_ok();
    HDR_ACTIVE.store(want_hdr && ok, Ordering::Relaxed);
    if want_hdr {
        if ok {
            tracing::info!("swap chain: HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) active");
        } else {
            tracing::warn!("swap chain: SetColorSpace1(HDR10) failed; presenting SDR");
        }
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    #[test]
    fn startup_hdr_settings_do_not_reset_uninitialized_render_resources() {
        let revision = Revision::default();
        // hdr=on and an explicit peak loaded before display enumeration.
        revision.change();
        revision.change();
        assert!(!revision.pending());
        assert!(!revision.present());
        // The first real menu change after enumeration must still work.
        revision.start();
        assert!(!revision.pending());
        revision.change();
        assert!(revision.pending());
        revision.resetting();
        assert!(!revision.pending());
        assert!(revision.present());
    }
    #[test]
    fn later_edits_cannot_switch_presentation_ahead_of_the_native_mode() {
        let sdr = (1, 0);
        let hdr = (2, 1000.0f32.to_bits());
        assert_eq!(
            selection(u64::MAX, hdr),
            hdr,
            "boot uses the initial choice"
        );
        let taken = (u64::from(sdr.0) << 32) | u64::from(sdr.1);
        assert_eq!(selection(taken, hdr), sdr, "wait for the renderer to reset");
        let taken = (u64::from(hdr.0) << 32) | u64::from(hdr.1);
        assert_eq!(selection(taken, sdr), hdr, "a second edit remains pending");
    }
    #[test]
    fn hdr_changes_wait_for_reset_then_refresh_presentation_once() {
        let revision = Revision::default();
        revision.start();
        assert!(!revision.pending());
        revision.change();
        assert!(revision.pending());
        assert!(
            !revision.present(),
            "do not change DXGI while the title still renders the old mode"
        );
        revision.resetting();
        assert!(!revision.pending());
        assert!(
            revision.present(),
            "same-size buffers still need a color-space update"
        );
        assert!(!revision.present());
        revision.change();
        revision.resetting();
        revision.change();
        assert!(
            revision.pending(),
            "a second edit during reset must not be lost"
        );
        assert!(revision.present());
        revision.resetting();
        assert!(revision.present());
    }
    #[test]
    fn peak_calibration_changes_and_default_restores_the_display() {
        let native = Some([0.001, 1500.0, 600.0]);
        assert_eq!(calibrated(native, Some(400.0)), Some([0.001, 400.0, 400.0]));
        assert_eq!(
            calibrated(native, Some(1000.0)),
            Some([0.001, 1000.0, 600.0])
        );
        assert_eq!(calibrated(native, None), native);
        assert_eq!(calibrated(None, Some(1000.0)), None);
    }
}
