#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub page: u32,
    pub code: u32,
    pub is_switch: bool,
}

pub const BACK: Usage = Usage {
    page: 12,
    code: 0x224,
    is_switch: false,
};
pub const HOME: Usage = Usage {
    page: 12,
    code: 64,
    is_switch: false,
};
pub const POWER: Usage = Usage {
    page: 12,
    code: 48,
    is_switch: false,
};
