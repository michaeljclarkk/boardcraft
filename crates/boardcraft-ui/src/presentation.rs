/// Presentation of the shared UI, independent of the transport or host OS.
/// Any shell can opt into the mobile presentation, including its dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiPresentation {
    Desktop,
    Mobile,
}

impl Default for UiPresentation {
    fn default() -> Self {
        if cfg!(target_os = "android") {
            Self::Mobile
        } else {
            Self::Desktop
        }
    }
}

impl UiPresentation {
    pub fn is_touch(self) -> bool {
        self == Self::Mobile
    }
}
