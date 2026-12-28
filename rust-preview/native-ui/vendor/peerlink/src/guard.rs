//! A runtime can die while its process lives on: Tokio's I/O driver panics when
//! the system runs out of resources (Windows error 1450), listeners stay bound
//! and nothing moves any more. Whoever only watches the process never learns.
//!
//! Nothing here starts by itself.
use std::{
    sync::mpsc::{RecvTimeoutError, channel},
    time::Duration,
};
use tokio::{net::UdpSocket, runtime::Handle};

/// For a process whose only work is the transport: any panic, on any thread and
/// in any build profile, ends it, so that its supervisor starts a fresh one.
pub fn exit_on_panic(code: i32) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        std::process::exit(code);
    }));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beat {
    /// A packet went out and came back through the runtime's I/O driver.
    Alive,
    /// The runtime answers but the system refused a socket. Often passes.
    Starved,
    /// No answer at all.
    Silent,
}

/// Sends one packet to itself on loopback through the runtime. Blocks the
/// calling thread, which must not belong to that runtime.
pub fn beat(runtime: &Handle, patience: Duration) -> Beat {
    let (tx, rx) = channel();
    let task = runtime.spawn(async move {
        let around = async {
            let socket = UdpSocket::bind("127.0.0.1:0").await?;
            socket.connect(socket.local_addr()?).await?;
            socket.send(b"beat").await?;
            socket.recv(&mut [0; 4]).await
        };
        let _ = tx.send(around.await.is_ok());
    });
    let heard = rx.recv_timeout(patience);
    task.abort();
    match heard {
        Ok(true) => Beat::Alive,
        Ok(false) => Beat::Starved,
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => Beat::Silent,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Patience {
    pub every: Duration,
    pub answer: Duration,
    /// Silent beats in a row before the runtime counts as dead.
    pub silent: u32,
    /// Starved beats in a row before it does.
    pub starved: u32,
}
impl Default for Patience {
    fn default() -> Self {
        Self {
            every: Duration::from_secs(10),
            answer: Duration::from_secs(10),
            silent: 3,
            starved: 60,
        }
    }
}

/// Watches from a plain thread, which outlives the runtime. `dead` runs once.
pub fn watch(
    runtime: Handle,
    patience: Patience,
    dead: impl FnOnce(Beat) + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("peerlink-guard".into())
        .spawn(move || {
            let (mut silent, mut starved) = (0, 0);
            loop {
                std::thread::sleep(patience.every);
                let heard = beat(&runtime, patience.answer);
                (silent, starved) = match heard {
                    Beat::Alive => (0, 0),
                    Beat::Starved => (0, starved + 1),
                    Beat::Silent => (silent + 1, starved),
                };
                if silent >= patience.silent || starved >= patience.starved {
                    return dead(heard);
                }
            }
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    }
    #[test]
    fn a_stuck_runtime_is_noticed_and_a_live_one_is_left_alone() {
        let quick = Patience {
            every: Duration::from_millis(20),
            answer: Duration::from_millis(300),
            silent: 2,
            starved: 2,
        };
        let live = runtime();
        let (tx, told) = channel();
        watch(live.handle().clone(), quick, move |_| tx.send(()).unwrap()).unwrap();
        assert!(told.recv_timeout(Duration::from_millis(900)).is_err());

        let stuck = runtime();
        let (hold, held) = channel::<()>();
        let held = std::sync::Arc::new(std::sync::Mutex::new(held));
        for _ in 0..2 {
            let held = held.clone();
            stuck.spawn(async move {
                let _ = held.lock().map(|held| held.recv());
            });
        }
        let (tx, told) = channel();
        watch(stuck.handle().clone(), quick, move |beat| {
            tx.send(beat).unwrap()
        })
        .unwrap();
        assert_eq!(
            told.recv_timeout(Duration::from_secs(5)).unwrap(),
            Beat::Silent
        );
        drop(hold);
        stuck.shutdown_background();
    }
    #[test]
    fn a_panic_on_a_worker_ends_the_process() {
        const CHILD: &str = "PEERLINK_GUARD_CHILD";
        if std::env::var_os(CHILD).is_some() {
            exit_on_panic(70);
            let runtime = runtime();
            runtime.spawn(async { panic!("worker") });
            std::thread::sleep(Duration::from_secs(20));
            return;
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "guard::tests::a_panic_on_a_worker_ends_the_process",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap()
            .status;
        assert_eq!(status.code(), Some(70));
    }
}
