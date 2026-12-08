//! The job queue (PLAN §1): plans run off the UI thread, one at a time, with
//! their log streamed to the UI. Jobs keep the process alive after the window
//! hides (decision 14); the binary checks [`Queue::busy`] before exiting.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::plan::{Plan, Step};

/// Runs one step. The binary implements this with real programs; tests use fakes.
pub trait Executor: Send + Sync + 'static {
    fn run(&self, step: &Step, log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Queued {
        id: u64,
        title: String,
    },
    Started {
        id: u64,
    },
    Line {
        id: u64,
        text: String,
    },
    /// Fraction of steps done.
    Progress {
        id: u64,
        fraction: f32,
        step: String,
    },
    Finished {
        id: u64,
        result: Result<(), String>,
        cancelled: bool,
    },
}

struct Pending {
    id: u64,
    plan: Plan,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone)]
pub struct Queue {
    tx: Sender<Pending>,
    cancels: Arc<Mutex<Vec<(u64, Arc<AtomicBool>)>>>,
    active: Arc<AtomicUsize>,
    next: Arc<Mutex<u64>>,
    events: Sender<Event>,
}

impl Queue {
    /// Starts the worker; events arrive on the returned receiver. `wake` is
    /// called after every event (the UI asks for a repaint there).
    pub fn start(exec: Arc<dyn Executor>, wake: Arc<dyn Fn() + Send + Sync>) -> (Queue, Receiver<Event>) {
        let (tx, rx) = channel::<Pending>();
        let (etx, erx) = channel::<Event>();
        let active = Arc::new(AtomicUsize::new(0));
        let cancels: Arc<Mutex<Vec<(u64, Arc<AtomicBool>)>>> = Arc::new(Mutex::new(Vec::new()));
        let q = Queue { tx, cancels: cancels.clone(), active: active.clone(), next: Arc::new(Mutex::new(1)), events: etx.clone() };
        std::thread::Builder::new()
            .name("control-jobs".into())
            .spawn(move || {
                let send = |e: Event| {
                    let _ = etx.send(e);
                    wake();
                };
                for p in rx {
                    send(Event::Started { id: p.id });
                    let n = p.plan.steps.len().max(1);
                    let mut result = Ok(());
                    for (i, step) in p.plan.steps.iter().enumerate() {
                        if p.cancel.load(Ordering::SeqCst) {
                            break;
                        }
                        send(Event::Progress { id: p.id, fraction: i as f32 / n as f32, step: step_label(step) });
                        let id = p.id;
                        let mut log = |l: &str| send(Event::Line { id, text: l.to_string() });
                        if let Err(e) = exec.run(step, &mut log, &p.cancel) {
                            result = Err(e);
                            break;
                        }
                    }
                    let cancelled = p.cancel.load(Ordering::SeqCst);
                    cancels.lock().unwrap_or_else(|e| e.into_inner()).retain(|(i, _)| *i != p.id);
                    active.fetch_sub(1, Ordering::SeqCst);
                    send(Event::Finished { id: p.id, result, cancelled });
                }
            })
            .expect("job thread");
        (q, erx)
    }

    pub fn submit(&self, plan: Plan) -> u64 {
        let id = {
            let mut n = self.next.lock().unwrap_or_else(|e| e.into_inner());
            *n += 1;
            *n - 1
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancels.lock().unwrap_or_else(|e| e.into_inner()).push((id, cancel.clone()));
        self.active.fetch_add(1, Ordering::SeqCst);
        let _ = self.events.send(Event::Queued { id, title: plan.title.clone() });
        let _ = self.tx.send(Pending { id, plan, cancel });
        id
    }

    pub fn cancel(&self, id: u64) {
        if let Some((_, c)) = self.cancels.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(i, _)| *i == id) {
            c.store(true, Ordering::SeqCst);
        }
    }

    /// Queued or running jobs.
    pub fn busy(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }
}

pub fn step_label(s: &Step) -> String {
    match s {
        Step::Run { cmd } => cmd.display(),
        Step::Elevated { ops } => ops.iter().map(|o| o.describe()).collect::<Vec<_>>().join("; "),
        Step::Trash { paths } => format!("Move {} item(s) to the Trash", paths.len()),
        Step::Link { app, action, .. } => format!("Ask {app}: {action}"),
        Step::Quit { name, .. } => format!("Quit {name}"),
        Step::Verify { .. } => "Check the result".into(),
        Step::Write { path, .. } => format!("Write {}", path.display()),
        Step::Note { text } => text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Cmd;
    use std::time::Duration;

    struct Fake;
    impl Executor for Fake {
        fn run(&self, step: &Step, log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Result<(), String> {
            match step {
                Step::Run { cmd } if cmd.program == "fail" => Err("exit 1".into()),
                Step::Run { cmd } if cmd.program == "slow" => {
                    for _ in 0..200 {
                        if cancel.load(Ordering::SeqCst) {
                            return Err("cancelled".into());
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(())
                }
                other => {
                    log(&step_label(other));
                    Ok(())
                }
            }
        }
    }

    fn collect(rx: &Receiver<Event>, until_finished: usize) -> Vec<Event> {
        let mut v = Vec::new();
        let mut done = 0;
        while done < until_finished {
            let e = rx.recv_timeout(Duration::from_secs(5)).expect("event");
            if matches!(e, Event::Finished { .. }) {
                done += 1;
            }
            v.push(e);
        }
        v
    }

    #[test]
    fn runs_in_order_and_reports() {
        let (q, rx) = Queue::start(Arc::new(Fake), Arc::new(|| {}));
        let a = q.submit(Plan::new("A").step(Step::Run { cmd: Cmd::new("echo", &["hi"]) }));
        let b = q.submit(Plan::new("B").step(Step::Run { cmd: Cmd::new("fail", &[]) }).step(Step::Note { text: "never".into() }));
        assert!(q.busy() >= 1);
        let ev = collect(&rx, 2);
        assert!(ev.contains(&Event::Line { id: a, text: "echo hi".into() }));
        assert!(ev.contains(&Event::Finished { id: a, result: Ok(()), cancelled: false }));
        assert!(ev.contains(&Event::Finished { id: b, result: Err("exit 1".into()), cancelled: false }));
        assert!(!ev.iter().any(|e| matches!(e, Event::Line { text, .. } if text == "never")));
        assert_eq!(q.busy(), 0);
    }

    #[test]
    fn cancel() {
        let (q, rx) = Queue::start(Arc::new(Fake), Arc::new(|| {}));
        let a = q.submit(Plan::new("Slow").step(Step::Run { cmd: Cmd::new("slow", &[]) }));
        std::thread::sleep(Duration::from_millis(30));
        q.cancel(a);
        let ev = collect(&rx, 1);
        assert!(ev.iter().any(|e| matches!(e, Event::Finished { id, cancelled: true, .. } if *id == a)));
    }
}
