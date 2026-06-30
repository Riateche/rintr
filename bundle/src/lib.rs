pub const CORE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/core_parsed.postcard"));
pub const ALLOC: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/alloc_parsed.postcard"));
pub const STD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/std_parsed.postcard"));
