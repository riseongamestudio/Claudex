//! Does the picture show what is behind the window, wherever either goes? For
//! some seconds two plain windows of its own lie on the screen, with a backdrop
//! over them. Nothing is activated.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use claudex_stats_blur_spike::windows_integration::configure_backdrop;
    use std::time::{Duration, Instant};
    use windows::{
        core::w,
        Win32::{
            Foundation::*,
            Graphics::Gdi::*,
            System::LibraryLoader::GetModuleHandleW,
            UI::{HiDpi::*, WindowsAndMessaging::*},
        },
    };
    unsafe extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        DefWindowProcW(h, m, a, b)
    }
    fn pump(milliseconds: u64) {
        let until = Instant::now() + Duration::from_millis(milliseconds);
        let mut message = MSG::default();
        while Instant::now() < until {
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&message) };
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    const QUIET: WINDOW_EX_STYLE = WINDOW_EX_STYLE(
        WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0 | WS_EX_TRANSPARENT.0,
    );
    const RED: u32 = 0x0000ff;
    const BLUE: u32 = 0xff0000;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        let window = |class, style, x, y, wide, tall| {
            let hwnd = CreateWindowExW(
                QUIET | style,
                class,
                w!(""),
                WS_POPUP,
                x,
                y,
                wide,
                tall,
                None,
                None,
                Some(instance),
                None,
            )
            .unwrap();
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            hwnd
        };
        for (class, colour) in [
            (w!("cdxBlue"), BLUE),
            (w!("cdxRed"), RED),
            (w!("cdxFront"), 0),
        ] {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                hbrBackground: CreateSolidBrush(COLORREF(colour)),
                lpszClassName: class,
                ..Default::default()
            });
        }
        let go = |hwnd, x, y| {
            let still = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
            SetWindowPos(hwnd, None, x, y, 0, 0, still).unwrap();
        };
        let (mut red_at, mut at) = ((300, 200), (120, 120));
        window(w!("cdxBlue"), Default::default(), 100, 100, 800, 500);
        let red = window(
            w!("cdxRed"),
            Default::default(),
            red_at.0,
            red_at.1,
            150,
            150,
        );
        let front = window(w!("cdxFront"), WS_EX_LAYERED, at.0, at.1, 300, 250);
        configure_backdrop(front.0 as isize, 10.).unwrap();
        pump(400);
        let mut bad = 0;
        // Across the left edge of the red window, where only a blur mixes both.
        let blurred = |at: (i32, i32), red: (i32, i32)| {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, 40, 1);
            let old = SelectObject(memory, bitmap.into());
            let y = red.1.max(at.1) + 60;
            BitBlt(memory, 0, 0, 40, 1, Some(screen), red.0 - 20, y, SRCCOPY).unwrap();
            let mixed = (0..40).filter(|x| {
                let pixel = GetPixel(memory, *x, 0).0;
                pixel & 255 > 40 && pixel >> 16 & 255 > 40
            });
            let mixed = mixed.count() > 3;
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            mixed
        };
        // Its own window is as good as clear, so the screen has the picture. The
        // blur tells it from the windows themselves at the edges of the red one.
        let mut check = |what: &str, at: (i32, i32), red: (i32, i32)| {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, 300, 250);
            let old = SelectObject(memory, bitmap.into());
            BitBlt(memory, 0, 0, 300, 250, Some(screen), at.0, at.1, SRCCOPY).unwrap();
            let read = |x: i32, y: i32| GetPixel(memory, x - at.0, y - at.1).0;
            let (mut wrong, mut mixed, mut seen) = (0, 0, 0);
            for y in (at.1 + 12..at.1 + 238).step_by(9) {
                for x in (at.0 + 12..at.0 + 288).step_by(3) {
                    let inside = |by: i32| {
                        (red.0 - by..red.0 + 150 + by).contains(&x)
                            && (red.1 - by..red.1 + 150 + by).contains(&y)
                    };
                    let pixel = read(x, y);
                    let (r, b) = (pixel & 255, pixel >> 16 & 255);
                    seen += 1;
                    if inside(-14) || !inside(14) {
                        wrong += i32::from((r > 128) != inside(0) || (b > 128) == inside(0));
                    } else {
                        mixed += i32::from(r > 40 && b > 40);
                    }
                }
            }
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            let ok = wrong <= seen / 100 && mixed > 4;
            println!(
                "{} {what}: {wrong} of {seen} wrong, {mixed} blurred",
                if ok { "ok" } else { "BAD" }
            );
            bad += i32::from(!ok);
        };
        check("at first", at, red_at);
        at = (380, 280);
        go(front, at.0, at.1);
        pump(300);
        check("after a jump", at, red_at);
        for step in 1..=50 {
            at = (380 - step * 4, 280 - step * 3);
            go(front, at.0, at.1);
            pump(8);
        }
        pump(300);
        check("after a drag", at, red_at);
        red_at = (230, 180);
        go(red, red_at.0, red_at.1);
        pump(300);
        check("with another behind it moved", at, red_at);
        // With rests on the way, each of which takes a new picture, and so does
        // each start: none of them may leave the window without one.
        let (mut frames, mut bare) = (0, 0);
        for step in 0..160 {
            if step % 20 == 0 {
                let until = Instant::now() + Duration::from_millis(350);
                while Instant::now() < until {
                    pump(3);
                    frames += 1;
                    bare += i32::from(!blurred(at, red_at));
                }
            }
            at.0 += if step / 40 % 2 == 0 { -2 } else { 2 };
            go(front, at.0, at.1);
            pump(4);
            frames += 1;
            bare += i32::from(!blurred(at, red_at));
        }
        println!("{bare} of {frames} frames without a picture");
        bad += i32::from(bare > 0);
        configure_backdrop(front.0 as isize, 32.).unwrap();
        // Windows that move by themselves, as chat heads do, first over the
        // glass and then under it: what is far from them has to stay as it was.
        go(red, 700, 400);
        at = (380, 200);
        go(front, at.0, at.1);
        let head = |x| window(w!("cdxRed"), Default::default(), x, 260, 50, 50);
        let x_of = |hwnd| {
            let mut at = RECT::default();
            GetWindowRect(hwnd, &mut at).unwrap();
            at.left
        };
        let heads = [head(400), head(406), head(412)];
        pump(400);
        for over in [true, false] {
            if !over {
                let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                for head in heads {
                    SetWindowPos(head, Some(front), 0, 0, 0, 0, still).unwrap();
                }
                pump(300);
                let screen = GetDC(None);
                let shown = GetPixel(screen, x_of(heads[0]) + 25, 285).0 & 255;
                ReleaseDC(None, screen);
                println!(
                    "{} one put under it shows: {shown}",
                    if shown > 200 { "ok" } else { "BAD" }
                );
                bad += i32::from(shown <= 200);
            }
            // The brightest and the darkest that the blue was, and how much red
            // there was beside a head that lies over the glass.
            let (mut least, mut most, mut stain) = (255, 0, 0);
            let begun = Instant::now();
            let mut frames = 0;
            while begun.elapsed() < Duration::from_secs(3) {
                let along = (begun.elapsed().as_secs_f32() * 4.).sin() * 90.;
                let x = 500 + along as i32;
                for (i, head) in heads.iter().enumerate() {
                    go(*head, x + 6 * i as i32, 260);
                }
                pump(4);
                let screen = GetDC(None);
                let memory = CreateCompatibleDC(Some(screen));
                let bitmap = CreateCompatibleBitmap(screen, 300, 250);
                let old = SelectObject(memory, bitmap.into());
                BitBlt(memory, 0, 0, 300, 250, Some(screen), at.0, at.1, SRCCOPY).unwrap();
                for (px, py) in [(20, 20), (280, 20), (150, 140), (20, 230), (280, 230)] {
                    let blue = GetPixel(memory, px, py).0 >> 16 & 255;
                    least = least.min(blue);
                    most = most.max(blue);
                }
                stain = stain.max(GetPixel(memory, x - 5 - at.0, 285 - at.1).0 & 255);
                SelectObject(memory, old);
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(memory);
                ReleaseDC(None, screen);
                frames += 1;
            }
            let ok = most - least < 12 && (!over || stain < 40);
            println!(
                "{} heads {}: blue {least} to {most}, red beside {stain}, {frames} frames",
                if ok { "ok" } else { "BAD" },
                if over { "over it" } else { "under it" }
            );
            bad += i32::from(!ok);
        }
        // Back over it without a move: no more of it than itself.
        let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        for head in heads {
            SetWindowPos(head, Some(HWND_TOPMOST), 0, 0, 0, 0, still).unwrap();
        }
        pump(300);
        let screen = GetDC(None);
        let stain = GetPixel(screen, x_of(heads[0]) - 5, 285).0 & 255;
        ReleaseDC(None, screen);
        println!(
            "{} one put over it again: red beside {stain}",
            if stain < 40 { "ok" } else { "BAD" }
        );
        bad += i32::from(stain >= 40);
        configure_backdrop(front.0 as isize, 0.).unwrap();
        std::process::exit(bad);
    }
}
