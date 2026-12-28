//! The monitor paints its rounded surface/focus ring in Slint. DWM must not
//! add a second rim, including after activation, theme or compositor changes.

pub const NC_POLICY: u32 = 2;
pub const CORNERS: u32 = 33;
pub const BORDER_COLOR: u32 = 34;
pub const CLIENT_FRAME: [(u32, u32); 3] = [
    (NC_POLICY, 1),              // DWMNCRP_DISABLED
    (CORNERS, 1),                // DWMWCP_DONOTROUND
    (BORDER_COLOR, 0xffff_fffe), // DWMWA_COLOR_NONE, not DEFAULT (0xffffffff)
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_native_frame_never_requests_system_border_or_rounding() {
        assert_eq!(CLIENT_FRAME, [(2, 1), (33, 1), (34, 0xffff_fffe)]);
        assert!(!CLIENT_FRAME.iter().any(|(_, value)| *value == 0xffff_ffff));
    }
}
