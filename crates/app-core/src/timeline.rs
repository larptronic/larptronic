//! Rewind (§4.7): a run can be sought back to any earlier time. The input log (every
//! stimulus, injected or scripted) is replayed from the nearest keyframe, or from t = 0;
//! determinism makes the replayed state the same as the original one.

use crate::project::Project;
use crate::sim::{Action, Firmware, RunReport, Simulator, Stimulus};
use sim_core::{PS_PER_MS, PS_PER_S, SimTime};
use std::collections::BTreeMap;

/// Virtual time between keyframes.
pub const KEYFRAME_EVERY: SimTime = PS_PER_S;
/// shortcut: oldest keyframes are dropped past this (seeks before them replay from t = 0);
/// thin them out instead if long runs need fast seeks everywhere.
const MAX_KEYFRAMES: usize = 64;

pub struct Timeline {
    project: Project,
    firmware: BTreeMap<String, Firmware>,
    sim: Simulator,
    /// Snapshots in time order; none when a fast board makes them impossible.
    keyframes: Vec<Simulator>,
    /// Furthest time reached since the run (or its last fork) started.
    end: SimTime,
}

impl Timeline {
    pub fn new(
        project: Project,
        firmware: BTreeMap<String, Firmware>,
        stimuli: Vec<Stimulus>,
    ) -> Result<Self, String> {
        let sim = Simulator::new(project.clone(), &firmware, stimuli)?;
        Ok(Self {
            project,
            firmware,
            sim,
            keyframes: vec![],
            end: 0,
        })
    }

    pub fn sim(&mut self) -> &mut Simulator {
        &mut self.sim
    }

    pub fn report(&mut self) -> RunReport {
        let mut r = self.sim.report();
        r.end_ms = Some(self.end as f64 / PS_PER_MS as f64);
        r
    }

    pub fn run_until(&mut self, t_end: SimTime) {
        loop {
            let next = (self.sim.now() / KEYFRAME_EVERY + 1) * KEYFRAME_EVERY;
            if next > t_end {
                break;
            }
            self.sim.run_until(next);
            if self.keyframes.last().is_none_or(|k| k.now() < next) {
                let Some(k) = self.sim.keyframe() else { break };
                if self.keyframes.len() == MAX_KEYFRAMES {
                    self.keyframes.remove(0);
                }
                self.keyframes.push(k);
            }
        }
        self.sim.run_until(t_end);
        self.end = self.end.max(self.sim.now());
    }

    /// Goes to `t`: forward by running, back by replaying the log (future inputs included).
    pub fn seek(&mut self, t: SimTime) -> Result<(), String> {
        if t < self.sim.now() {
            let log = std::mem::take(&mut self.sim.stimuli);
            self.sim = match self.keyframes.iter().rev().find(|k| k.now() <= t) {
                Some(k) => k.clone(),
                None => Simulator::new(self.project.clone(), &self.firmware, vec![])?,
            };
            // Keyframe and log share every entry before its `next_stim` (inputs only go after).
            self.sim.stimuli = log;
        }
        self.run_until(t);
        Ok(())
    }

    /// A new input forks the run: injected inputs after now and later keyframes are dropped.
    pub fn inject(&mut self, part: &str, action: Action) -> Result<(), String> {
        self.sim.inject(part, action)?;
        let (now, next) = (self.sim.now(), self.sim.next_stim);
        let mut i = 0;
        self.sim.stimuli.retain(|(.., injected)| {
            i += 1;
            i <= next || !injected
        });
        self.keyframes.retain(|k| k.now() <= now);
        self.end = now;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(path: &str) -> String {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/");
        std::fs::read_to_string(format!("{root}{path}")).unwrap()
    }

    fn summary(tl: &mut Timeline) -> String {
        let r = tl.sim().report();
        format!("{} {:?} {:?}", r.trace_hash, r.serial, r.leds_ma)
    }

    /// §10.6: rewinding, forking with the same input and replaying give the reference run.
    fn rewind_matches(new: impl Fn() -> Timeline, at_ms: u64, (part, action): (&str, Action)) {
        let (at, end) = (at_ms * PS_PER_MS, 2500 * PS_PER_MS);
        let mut tl = new();
        tl.run_until(at);
        tl.inject(part, action.clone()).unwrap();
        tl.run_until(end);
        let reference = summary(&mut tl);

        let mut tl = new();
        tl.run_until(end);
        assert_eq!(tl.keyframes.len(), 2, "keyframes at 1 s and 2 s");
        assert_ne!(summary(&mut tl), reference, "the input changes the run");
        tl.seek(at).unwrap();
        tl.inject(part, action).unwrap();
        assert_eq!(tl.keyframes.len(), 1, "the 2 s keyframe is another future");
        assert_eq!(
            tl.report().end_ms,
            Some(at_ms as f64),
            "the timeline ends at the fork"
        );
        tl.run_until(end);
        assert_eq!(summary(&mut tl), reference, "fork from the 1 s keyframe");
        for t in [at / 2, 2200 * PS_PER_MS] {
            tl.seek(t).unwrap();
            tl.run_until(end);
            assert_eq!(summary(&mut tl), reference, "replay from {t} ps");
        }
    }

    #[test]
    fn accurate_avr_rewinds_through_keyframes() {
        let new = || {
            let project = Project::from_json(&ex("uno-accurate/project.json")).unwrap();
            let fw = ex("uno-accurate/firmware/uno/firmware.hex").into_bytes();
            let stimuli = serde_json::from_str(&ex("uno-accurate/stimuli/default.json")).unwrap();
            Timeline::new(project, [("uno".into(), fw.into())].into(), stimuli).unwrap()
        };
        rewind_matches(new, 1300, ("btn", Action::Press));
    }

    #[test]
    fn script_components_rewind_through_keyframes() {
        let new = || {
            let project = Project::from_json(&ex("user-component/project.json")).unwrap();
            Timeline::new(project, BTreeMap::new(), vec![]).unwrap()
        };
        // The Uno has no firmware here: the input only shows in the trace.
        let serial = Action::Serial { text: "x".into() };
        rewind_matches(new, 1300, ("uno", serial));
    }
}
