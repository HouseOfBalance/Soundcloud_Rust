#[path = "../../../../desktop/src/audio/cache.rs"]
pub mod cache;

pub mod eq {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
    pub struct CustomEqPreset {
        pub name: String,
        pub gains: [f32; 10],
    }
}
