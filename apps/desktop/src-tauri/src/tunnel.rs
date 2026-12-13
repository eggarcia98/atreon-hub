use std::process::Child;
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

#[derive(Default)]
pub(crate) enum Tunnel {
    #[default]
    Starting,
    Running(Child),
    Reconnecting,
    Closed,
}

#[derive(Default)]
pub(crate) struct Connection {
    state: Mutex<Tunnel>,
    attempt: Mutex<()>,
}

impl Connection {
    pub(crate) fn state(&self) -> MutexGuard<'_, Tunnel> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn closed(&self) -> bool {
        matches!(*self.state(), Tunnel::Closed)
    }

    pub(crate) fn open(&self, open: impl FnOnce() -> Result<Child, String>) -> Result<(), String> {
        let _attempt = self.attempt.lock().unwrap_or_else(|p| p.into_inner());
        if self.closed() {
            return Err("The connection was closed.".into());
        }
        let mut child = open()?;
        let mut state = self.state();
        if matches!(*state, Tunnel::Closed) {
            stop(&mut child);
            return Err("The connection was closed.".into());
        }
        *state = Tunnel::Running(child);
        Ok(())
    }

    pub(crate) fn close(&self) {
        let previous = std::mem::replace(&mut *self.state(), Tunnel::Closed);
        if let Tunnel::Running(mut child) = previous {
            stop(&mut child);
        }
        // Wait for an in-flight attempt to observe cancellation and reap SSH.
        drop(self.attempt.lock().unwrap_or_else(|p| p.into_inner()));
    }

    pub(crate) fn supervise(
        &self,
        poll_interval: Duration,
        retry_delay: Duration,
        mut open: impl FnMut() -> Result<Child, String>,
    ) {
        loop {
            let reconnect = {
                let mut state = self.state();
                match &mut *state {
                    Tunnel::Running(child) => {
                        if matches!(child.try_wait(), Ok(None)) {
                            false
                        } else {
                            stop(child);
                            *state = Tunnel::Reconnecting;
                            true
                        }
                    }
                    Tunnel::Closed | Tunnel::Starting => return,
                    Tunnel::Reconnecting => true,
                }
            };
            if !reconnect {
                thread::sleep(poll_interval);
                continue;
            }
            if self.open(&mut open).is_err() {
                thread::sleep(retry_delay);
            }
        }
    }
}

pub(crate) fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::{Arc, mpsc};
    use std::time::Instant;

    #[test]
    fn retries_failed_attempts_and_recovers_until_closed() {
        let connection = Arc::new(Connection::default());
        connection
            .open(|| {
                Command::new("/usr/bin/true")
                    .spawn()
                    .map_err(|e| e.to_string())
            })
            .unwrap();
        let (attempted, attempts) = mpsc::channel();
        let worker = Arc::clone(&connection);
        let supervisor = thread::spawn(move || {
            let mut count = 0;
            worker.supervise(Duration::from_millis(5), Duration::from_millis(5), || {
                count += 1;
                attempted.send(count).unwrap();
                match count {
                    1 | 2 => Err("offline".into()),
                    _ => Command::new("/bin/sleep")
                        .arg("30")
                        .spawn()
                        .map_err(|e| e.to_string()),
                }
            });
        });
        for expected in 1..=3 {
            assert_eq!(attempts.recv_timeout(Duration::from_secs(3)), Ok(expected));
        }
        let started = Instant::now();
        while !matches!(*connection.state(), Tunnel::Running(_)) {
            assert!(started.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        connection.close();
        supervisor.join().unwrap();
        assert!(connection.closed());
        assert!(attempts.try_recv().is_err());
    }
}
