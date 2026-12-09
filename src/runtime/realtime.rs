use crate::audio::AudioCommand;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, Ordering};

/// Commands the realtime block produces each audio cycle.
///
/// Built by the interpreter thread from the realtime block AST, then
/// swapped into the audio thread without a lock.
#[derive(Debug, Clone)]
pub struct RealtimeProgram {
    commands: Vec<CycleCommand>,
}

/// One instruction the audio thread executes each cycle.
#[derive(Debug, Clone)]
pub enum CycleCommand {
    Play { sample_id: u64 },
    SetVolume { sample_id: u64, volume: f32 },
    SetMasterVolume { volume: f32 },
}

impl RealtimeProgram {
    pub fn new(commands: Vec<CycleCommand>) -> Self {
        Self { commands }
    }

    pub fn commands(&self) -> &[CycleCommand] {
        &self.commands
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// Lock-free slot for swapping realtime programs between threads.
///
/// The interpreter writes a new program; the audio thread reads it.
/// At most one program is pending at a time — if the interpreter writes
/// faster than the audio thread reads, the intermediate version is
/// dropped (the DJ only cares about the latest edit).
pub struct ProgramSlot {
    pending: AtomicPtr<RealtimeProgram>,
}

impl std::fmt::Debug for ProgramSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramSlot").finish_non_exhaustive()
    }
}

// SAFETY: the slot only moves a `RealtimeProgram` between threads.
// Every pointer came from `Box::into_raw` and is owned by exactly one
// party after the atomic swap.
unsafe impl Send for ProgramSlot {}
unsafe impl Sync for ProgramSlot {}

impl ProgramSlot {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            pending: AtomicPtr::new(ptr::null_mut()),
        })
    }

    /// Publish a new program. If a previous pending program was not yet
    /// consumed, it is dropped here (on the interpreter thread).
    pub fn publish(&self, program: RealtimeProgram) {
        let new = Box::into_raw(Box::new(program));
        let old = self.pending.swap(new, Ordering::AcqRel);
        if !old.is_null() {
            // SAFETY: `old` came from `Box::into_raw` and no one else
            // holds it after the swap.
            drop(unsafe { Box::from_raw(old) });
        }
    }

    /// Take the pending program if one was published since the last take.
    /// Returns `None` if no new program is available.
    #[inline]
    pub fn take(&self) -> Option<RealtimeProgram> {
        let raw = self.pending.swap(ptr::null_mut(), Ordering::AcqRel);
        if raw.is_null() {
            None
        } else {
            // SAFETY: non-null pointer came from `Box::into_raw`.
            Some(*unsafe { Box::from_raw(raw) })
        }
    }
}

impl Drop for ProgramSlot {
    fn drop(&mut self) {
        let raw = *self.pending.get_mut();
        if !raw.is_null() {
            drop(unsafe { Box::from_raw(raw) });
        }
    }
}

/// Runs the current realtime program each audio cycle.
///
/// Lives on the audio thread. Checks the slot for a new program each
/// cycle and switches to it. Tracks which samples are already playing
/// so `play()` is idempotent.
pub struct CycleRunner {
    slot: Arc<ProgramSlot>,
    current: Option<RealtimeProgram>,
    playing: Vec<u64>,
}

impl std::fmt::Debug for CycleRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CycleRunner")
            .field("has_program", &self.current.is_some())
            .field("playing", &self.playing.len())
            .finish_non_exhaustive()
    }
}

impl CycleRunner {
    pub fn new(slot: Arc<ProgramSlot>) -> Self {
        Self {
            slot,
            current: None,
            playing: Vec::new(),
        }
    }

    /// Run one cycle. Returns the audio commands to send to the mixer.
    /// Does not allocate when the program has not changed and no new
    /// sounds need to start.
    #[inline]
    pub fn tick(&mut self) -> Vec<AudioCommand> {
        if let Some(program) = self.slot.take() {
            self.current = Some(program);
        }
        let Some(program) = &self.current else {
            return Vec::new();
        };

        let mut commands = Vec::new();
        for cmd in program.commands() {
            match cmd {
                CycleCommand::Play { sample_id } => {
                    if !self.playing.contains(sample_id) {
                        self.playing.push(*sample_id);
                        commands.push(AudioCommand::Stop {
                            sample_id: *sample_id,
                        });
                    }
                }
                CycleCommand::SetVolume { sample_id, volume } => {
                    commands.push(AudioCommand::SetVolume {
                        sample_id: *sample_id,
                        volume: *volume,
                    });
                }
                CycleCommand::SetMasterVolume { volume } => {
                    commands.push(AudioCommand::SetMasterVolume { volume: *volume });
                }
            }
        }
        commands
    }

    /// Mark a sample as stopped (called when the mixer reports it finished).
    pub fn sample_finished(&mut self, sample_id: u64) {
        self.playing.retain(|&id| id != sample_id);
    }

    /// Reset all tracking state (used on reload when constructor re-runs).
    pub fn reset(&mut self) {
        self.current = None;
        self.playing.clear();
    }

    pub fn has_program(&self) -> bool {
        self.current.is_some()
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;

    // --- RealtimeProgram ---

    #[test]
    fn empty_program() {
        let program = RealtimeProgram::new(vec![]);
        assert!(program.is_empty());
        assert!(program.commands().is_empty());
    }

    #[test]
    fn program_with_commands() {
        let program = RealtimeProgram::new(vec![
            CycleCommand::Play { sample_id: 1 },
            CycleCommand::SetVolume {
                sample_id: 1,
                volume: 0.5,
            },
        ]);
        assert!(!program.is_empty());
        assert_eq!(program.commands().len(), 2);
    }

    #[test]
    fn program_debug() {
        let program = RealtimeProgram::new(vec![]);
        assert!(format!("{program:?}").contains("RealtimeProgram"));
    }

    #[test]
    fn program_clone() {
        let program = RealtimeProgram::new(vec![CycleCommand::Play { sample_id: 1 }]);
        let cloned = program.clone();
        assert_eq!(cloned.commands().len(), 1);
    }

    #[test]
    fn cycle_command_debug() {
        let cmd = CycleCommand::Play { sample_id: 42 };
        assert!(format!("{cmd:?}").contains("42"));
    }

    #[test]
    fn cycle_command_clone() {
        let cmd = CycleCommand::SetMasterVolume { volume: 0.8 };
        let cloned = cmd.clone();
        assert!(
            matches!(cloned, CycleCommand::SetMasterVolume { volume } if (volume - 0.8).abs() < f32::EPSILON)
        );
    }

    // --- ProgramSlot ---

    #[test]
    fn slot_starts_empty() {
        let slot = ProgramSlot::new();
        assert!(slot.take().is_none());
    }

    #[test]
    fn slot_publish_and_take() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::Play {
            sample_id: 1,
        }]));
        let program = slot.take().unwrap();
        assert_eq!(program.commands().len(), 1);
        assert!(slot.take().is_none());
    }

    #[test]
    fn slot_publish_overwrites_pending() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::Play {
            sample_id: 1,
        }]));
        slot.publish(RealtimeProgram::new(vec![
            CycleCommand::Play { sample_id: 2 },
            CycleCommand::SetMasterVolume { volume: 0.5 },
        ]));
        let program = slot.take().unwrap();
        assert_eq!(program.commands().len(), 2);
    }

    #[test]
    fn slot_debug() {
        let slot = ProgramSlot::new();
        assert!(format!("{slot:?}").contains("ProgramSlot"));
    }

    #[test]
    fn slot_cross_thread() {
        let slot = ProgramSlot::new();
        let slot2 = Arc::clone(&slot);
        let handle = std::thread::spawn(move || {
            slot2.publish(RealtimeProgram::new(vec![CycleCommand::Play {
                sample_id: 99,
            }]));
        });
        handle.join().unwrap();
        let program = slot.take().unwrap();
        assert_eq!(program.commands().len(), 1);
    }

    #[test]
    fn slot_drop_cleans_pending() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::Play {
            sample_id: 1,
        }]));
        drop(slot);
    }

    // --- CycleRunner ---

    #[test]
    fn runner_no_program_returns_empty() {
        let slot = ProgramSlot::new();
        let mut runner = CycleRunner::new(slot);
        assert!(runner.tick().is_empty());
        assert!(!runner.has_program());
    }

    #[test]
    fn runner_picks_up_program() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::SetMasterVolume {
            volume: 0.8,
        }]));
        let mut runner = CycleRunner::new(slot);
        let cmds = runner.tick();
        assert_eq!(cmds.len(), 1);
        assert!(runner.has_program());
    }

    #[test]
    fn runner_play_idempotent() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::Play {
            sample_id: 1,
        }]));
        let mut runner = CycleRunner::new(slot);

        let cmds1 = runner.tick();
        assert_eq!(cmds1.len(), 1);

        let cmds2 = runner.tick();
        assert!(cmds2.is_empty());

        let cmds3 = runner.tick();
        assert!(cmds3.is_empty());
    }

    #[test]
    fn runner_play_100_cycles_starts_once() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::Play {
            sample_id: 1,
        }]));
        let mut runner = CycleRunner::new(slot);

        let mut total_play_commands = 0;
        for _ in 0..100 {
            for cmd in runner.tick() {
                if matches!(cmd, AudioCommand::Stop { .. }) {
                    total_play_commands += 1;
                }
            }
        }
        assert_eq!(total_play_commands, 1);
    }

    #[test]
    fn runner_set_volume_every_cycle() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::SetVolume {
            sample_id: 1,
            volume: 0.5,
        }]));
        let mut runner = CycleRunner::new(slot);

        for _ in 0..10 {
            let cmds = runner.tick();
            assert_eq!(cmds.len(), 1);
            assert!(matches!(cmds[0], AudioCommand::SetVolume { .. }));
        }
    }

    #[test]
    fn runner_swap_program() {
        let slot = ProgramSlot::new();
        let slot_ref = Arc::clone(&slot);
        slot.publish(RealtimeProgram::new(vec![CycleCommand::Play {
            sample_id: 1,
        }]));
        let mut runner = CycleRunner::new(slot_ref);

        runner.tick();

        slot.publish(RealtimeProgram::new(vec![
            CycleCommand::Play { sample_id: 1 },
            CycleCommand::SetVolume {
                sample_id: 1,
                volume: 0.3,
            },
        ]));

        let cmds = runner.tick();
        assert_eq!(cmds.len(), 1);
        assert!(matches!(cmds[0], AudioCommand::SetVolume { .. }));
    }

    #[test]
    fn runner_sample_finished_allows_restart() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::Play {
            sample_id: 1,
        }]));
        let mut runner = CycleRunner::new(slot);

        runner.tick();
        assert!(runner.tick().is_empty());

        runner.sample_finished(1);
        let cmds = runner.tick();
        assert_eq!(cmds.len(), 1);
    }

    #[test]
    fn runner_reset_clears_state() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![CycleCommand::Play {
            sample_id: 1,
        }]));
        let mut runner = CycleRunner::new(slot);
        runner.tick();
        assert!(runner.has_program());

        runner.reset();
        assert!(!runner.has_program());
        assert!(runner.tick().is_empty());
    }

    #[test]
    fn runner_debug() {
        let slot = ProgramSlot::new();
        let runner = CycleRunner::new(slot);
        let debug = format!("{runner:?}");
        assert!(debug.contains("CycleRunner"));
        assert!(debug.contains("has_program"));
    }

    #[test]
    fn runner_multiple_samples() {
        let slot = ProgramSlot::new();
        slot.publish(RealtimeProgram::new(vec![
            CycleCommand::Play { sample_id: 1 },
            CycleCommand::Play { sample_id: 2 },
            CycleCommand::Play { sample_id: 3 },
        ]));
        let mut runner = CycleRunner::new(slot);

        let cmds = runner.tick();
        assert_eq!(cmds.len(), 3);

        let cmds = runner.tick();
        assert!(cmds.is_empty());

        runner.sample_finished(2);
        let cmds = runner.tick();
        assert_eq!(cmds.len(), 1);
    }

    #[test]
    fn slot_concurrent_publish_and_take() {
        let slot = ProgramSlot::new();
        let writer = Arc::clone(&slot);
        let reader = Arc::clone(&slot);

        let w = std::thread::spawn(move || {
            for i in 0..1000 {
                writer.publish(RealtimeProgram::new(vec![CycleCommand::Play {
                    sample_id: i,
                }]));
            }
        });

        let r = std::thread::spawn(move || {
            let mut count = 0;
            for _ in 0..2000 {
                if reader.take().is_some() {
                    count += 1;
                }
                std::thread::yield_now();
            }
            count
        });

        w.join().unwrap();
        let taken = r.join().unwrap();
        assert!(taken > 0);
        assert!(taken <= 1000);
    }
}
