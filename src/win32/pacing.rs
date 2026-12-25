use super::*;
use std::{sync::mpsc, thread, time::Duration};

pub struct Pacer {
    wake: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
    pending: bool,
}
impl Pacer {
    pub fn new() -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("Frostbar vsync".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    let start = Instant::now();
                    // Remote/disconnected desktops may have no compositor clock.
                    if unsafe { DwmFlush() }.is_err()
                        || start.elapsed() < Duration::from_micros(500)
                    {
                        thread::sleep(Duration::from_millis(8));
                    }
                    notify(FRAME);
                }
            })
            .map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        Ok(Self {
            wake: Some(tx),
            worker: Some(worker),
            pending: false,
        })
    }
    pub fn request(&mut self) -> Result<()> {
        if !self.pending {
            self.wake
                .as_ref()
                .unwrap()
                .send(())
                .map_err(|_| Error::new(E_FAIL, "Frame worker stopped"))?;
            self.pending = true;
        }
        Ok(())
    }
    pub fn received(&mut self) {
        self.pending = false;
    }
}
impl Drop for Pacer {
    fn drop(&mut self) {
        self.wake.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
