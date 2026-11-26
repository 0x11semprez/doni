#[derive(Debug, Clone)]
pub enum AudioCommand {
    Play {
        sample_id: u64,
        data: std::sync::Arc<Vec<f32>>,
        sample_rate: u32,
        channels: u16,
    },
    Stop {
        sample_id: u64,
    },
    StopAll,
    SetVolume {
        sample_id: u64,
        volume: f32,
    },
    SetMasterVolume {
        volume: f32,
    },
    Shutdown,
}
