//! The thread that runs the simulation on while the editor shows a frame.
//!
//! Laying out a frame reads the simulator all over, so it has it to itself.
//! What comes after that, handing the picture to the graphics card and
//! waiting for the screen, does not need it, and is time to simulate in.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use super::cycles::Slice;
use super::run::Run;

/// A run that is back, and how it ended.
type Ended = (Run, Result<Slice, String>);

pub(super) struct Worker {
    /// Without it the thread ends.
    runs: Option<Sender<Run>>,
    ended: Receiver<Ended>,
    /// Set to have the run back.
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Whether it has a run.
    busy: bool,
}

impl Worker {
    pub fn new() -> std::io::Result<Worker> {
        let (runs, given) = channel::<Run>();
        let (done, ended) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let asked = stop.clone();
        let thread = std::thread::Builder::new().name("simulation".into()).spawn(move || {
            for mut run in given {
                let how = run.go_on(&|| asked.load(Ordering::Relaxed));
                if done.send((run, how)).is_err() {
                    break;
                }
            }
        })?;
        Ok(Worker { runs: Some(runs), ended, stop, thread: Some(thread), busy: false })
    }

    /// Has the thread go on with `run`.
    pub fn start(&mut self, run: Run) {
        self.stop.store(false, Ordering::Relaxed);
        self.busy = true;
        if self.runs.as_ref().is_none_or(|runs| runs.send(run).is_err()) {
            self.failed();
        }
    }

    /// Stops the run it was given, if any, and has it back.
    pub fn take_back(&mut self) -> Option<Ended> {
        if !std::mem::take(&mut self.busy) {
            return None;
        }
        self.stop.store(true, Ordering::Relaxed);
        Some(self.ended.recv().unwrap_or_else(|_| self.failed()))
    }

    /// The thread panicked: so does this one, as if it had run it itself.
    fn failed(&mut self) -> ! {
        match self.thread.take().map(JoinHandle::join) {
            Some(Err(panic)) => std::panic::resume_unwind(panic),
            _ => unreachable!("the thread goes on for as long as it is given runs"),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.runs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::run::{BreakWatch, Goal};
    use dls_core::{Circuit, Component, EvalContext, PinSpec, Simulator};

    /// A part that fails soon after the start.
    struct Faulty;

    impl Component for Faulty {
        fn type_name(&self) -> &'static str {
            "faulty"
        }

        fn pins(&self) -> Vec<PinSpec> {
            vec![PinSpec::output("out", 1)]
        }

        fn init(&mut self, ctx: &mut EvalContext<'_>) {
            ctx.wake_after(10);
        }

        fn evaluate(&mut self, _: &mut EvalContext<'_>) {
            panic!("no such state");
        }
    }

    #[test]
    #[should_panic(expected = "no such state")]
    fn a_part_that_panics_does_so_in_the_editor() {
        let mut circuit = Circuit::new("faulty");
        circuit.add_part("part", Box::new(Faulty), &[]).unwrap();
        let run = Run {
            sim: Box::new(Simulator::new(circuit)),
            waves: Default::default(),
            watch: BreakWatch { targets: Vec::new(), hit: None },
            goal: Goal::Time(100),
        };
        let mut worker = Worker::new().unwrap();
        worker.start(run);
        worker.take_back();
    }
}
