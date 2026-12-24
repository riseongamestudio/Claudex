use claudex_stats_blur_spike::{gaussian_blur_rgba, gaussian_kernel};

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0_u64, |sum, byte| {
        sum.wrapping_mul(1_099_511_628_211)
            .wrapping_add(*byte as u64)
    })
}

fn main() {
    #[cfg(windows)]
    if std::env::args().any(|arg| arg == "--composition-probe" || arg == "--owned-host-probe") {
        composition_probe().expect("Windows composition graph probe");
        return;
    }
    let (width, height) = (64, 48);
    let mut source = vec![0_u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * 4;
            source[i..i + 4].copy_from_slice(&[
                (x * 4) as u8,
                (y * 5) as u8,
                ((x + y) * 2) as u8,
                255,
            ]);
        }
    }
    for radius in [2.0_f32, 8.0] {
        let mut output = vec![0; source.len()];
        gaussian_blur_rgba(&source, &mut output, width, height, radius).unwrap();
        println!(
            "radius={radius:.1} taps={} checksum={}",
            gaussian_kernel(radius).unwrap().len(),
            checksum(&output)
        );
    }
}

#[cfg(windows)]
fn composition_probe() -> windows::core::Result<()> {
    use claudex_stats_blur_spike::windows_composition::GaussianBackdrop;
    use windows::{
        Win32::System::{
            Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
            WinRT::{
                CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA,
                DQTYPE_THREAD_CURRENT,
            },
        },
        UI::Composition::Compositor,
    };
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let options = DispatcherQueueOptions {
        dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_STA,
    };
    // This creates a dispatcher and an unattached composition graph only. No
    // HWND, DesktopWindowTarget, screen capture, ShowWindow or activation.
    let _dispatcher = unsafe { CreateDispatcherQueueController(options)? };
    let compositor = Compositor::new()?;
    if std::env::args().any(|arg| arg == "--owned-host-probe") {
        claudex_stats_blur_spike::windows_host::probe(&compositor)?;
        return Ok(());
    }
    let graph = GaussianBackdrop::new(&compositor, 2.0, 0.2)?;
    assert_eq!(graph.readback()?, (2.0, 0.2));
    graph.set_sigma(24.0)?;
    assert_eq!(graph.readback()?, (24.0, 0.2));
    graph.set_opacity(0.8)?;
    assert_eq!(graph.readback()?, (24.0, 0.8));
    graph.set_sigma(0.0)?;
    assert_eq!(graph.readback()?, (0.0, 0.8));
    println!("composition_graph=PASS radius=2,24,0 alpha=0.2,0.8 independent=true attached_hwnd=false desktop_capture=false");
    Ok(())
}
