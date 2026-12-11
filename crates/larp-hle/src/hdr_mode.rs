//! Refresh the title's cached HDR display capabilities at its render reset.
//! `XDisplayTryEnableHdrMode` is only called while the output is enumerated;
//! changing its answer alone cannot update a running renderer.

use std::sync::atomic::{AtomicUsize, Ordering};

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const ENUMERATE: usize = 0x5a3_8910;
const ENTRY: &[u8] = &[0x55, 0x41, 0x57, 0x41, 0x56, 0x56];
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static OUTPUT: AtomicUsize = AtomicUsize::new(0);

// Fields of the output object initialized by ENUMERATE. Its HDR branch
// writes these after XDisplayTryEnableHdrMode returns enabled. The format
// table is left alone: its first format is 10-bit in both SDR and HDR.
const FLAGS: usize = 0x268;
const LUMINANCE: usize = 0x274;
const ENABLED: usize = 0x280;
const HDR: u32 = 4;

extern "system" fn enumerating(output: usize) {
    // SAFETY: detour installed before title threads start; same signature
    // as the verified constructor's call at title+0x5a388a6.
    let original: extern "system" fn(usize) =
        unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    original(output);
    // The title owns this singleton output until display shutdown. Frame
    // resets do not destroy it (they rebuild the renderer from its data).
    OUTPUT.store(output, Ordering::Release);
    larp_gpu::hdr::native_initialized();
}

/// # Safety
/// The exact title image, with no title thread running.
pub unsafe fn install(hash: &str, base: usize, size: usize) {
    if !hash.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // Check the instructions defining every field we update, in addition
    // to the entry that the detour checks. No guessed offsets on other builds.
    let checks: &[(usize, &[u8])] = &[
        (0x5a3_897a, &[0x8b, 0x8e, 0x68, 0x02, 0, 0]),
        (0x5a3_8ad3, &[0x89, 0x8e, 0x68, 0x02, 0, 0]),
        (0x5a3_8ade, &[0xc5, 0xfb, 0x11, 0x86, 0x74, 0x02, 0, 0]),
        (0x5a3_8aeb, &[0xc5, 0xfa, 0x11, 0x86, 0x7c, 0x02, 0, 0]),
        (0x5a3_8af3, &[0xc6, 0x86, 0x80, 0x02, 0, 0, 1]),
    ];
    for &(rva, expected) in checks {
        if rva.checked_add(expected.len()).is_none_or(|end| end > size)
            // SAFETY: bounds checked against the mapped image.
            || unsafe { std::slice::from_raw_parts((base + rva) as *const u8, expected.len()) } != expected
        {
            tracing::warn!("HDR live mode: display layout check failed at title+{rva:#x}");
            return;
        }
    }
    // SAFETY: checked retail image, before its threads run.
    match unsafe {
        larp_loader::detour(
            base + ENUMERATE,
            ENTRY,
            &[],
            enumerating as *const () as usize,
            &ORIGINAL,
        )
    } {
        Ok(()) => larp_gpu::hdr::native_hooked(),
        Err(e) => tracing::warn!("HDR live mode: display hook not placed: {e}"),
    }
}

/// Called on the native render reset, after its workers have been drained
/// and before the renderer's resources and tone mapping are rebuilt.
pub fn resetting() {
    let output = OUTPUT.load(Ordering::Acquire);
    if output == 0 {
        return;
    }
    let info = larp_gpu::hdr::display_info();
    // SAFETY: the singleton captured from the verified enumerator. This
    // runs only at the title's render reset, never on the menu thread.
    unsafe {
        write_output(
            std::slice::from_raw_parts_mut(output as *mut u8, ENABLED + 1),
            info,
        )
    };
    tracing::info!(hdr = info.is_some(), luminance = ?info, "HDR display capabilities refreshed at frame reset");
}

fn write_output(output: &mut [u8], info: Option<[f32; 3]>) {
    let flags = u32::from_le_bytes(output[FLAGS..FLAGS + 4].try_into().unwrap());
    let flags = if info.is_some() {
        flags | HDR
    } else {
        flags & !HDR
    };
    output[FLAGS..FLAGS + 4].copy_from_slice(&flags.to_le_bytes());
    output[ENABLED] = u8::from(info.is_some());
    if let Some(nits) = info {
        for (i, nits) in nits.into_iter().enumerate() {
            output[LUMINANCE + i * 4..LUMINANCE + i * 4 + 4].copy_from_slice(&nits.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_hdr_updates_native_flags_and_calibration_and_can_return_to_sdr() {
        let mut output = [0x55; ENABLED + 2];
        output[FLAGS..FLAGS + 4].copy_from_slice(&0x5555_5551u32.to_le_bytes());
        let before = output;
        for nits in [[0.001, 1000.0, 600.0], [0.001, 400.0, 400.0]] {
            write_output(&mut output, Some(nits));
            assert_eq!(output[ENABLED], 1);
            assert_eq!(
                u32::from_le_bytes(output[FLAGS..FLAGS + 4].try_into().unwrap()),
                0x5555_5555
            );
            for (i, nits) in nits.into_iter().enumerate() {
                assert_eq!(
                    &output[LUMINANCE + i * 4..LUMINANCE + i * 4 + 4],
                    &nits.to_le_bytes()
                );
            }
        }
        write_output(&mut output, None);
        assert_eq!(output[ENABLED], 0);
        let flags = u32::from_le_bytes(output[FLAGS..FLAGS + 4].try_into().unwrap());
        assert_eq!(flags, 0x5555_5555 & !HDR);
        assert_eq!(output[..FLAGS], before[..FLAGS]);
        assert_eq!(output[FLAGS + 4..LUMINANCE], before[FLAGS + 4..LUMINANCE]);
        assert_eq!(output[ENABLED + 1], before[ENABLED + 1]);
    }
}
