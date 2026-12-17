//! A dedicated, read-only IMAP connection. All message and database work
//! stays in the normal sync job on a separate connection.
use super::{
    Account, Endpoint, Protocol, Result, authentication_rejected, command, folders::Mailbox, imap,
    line,
};
use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{Shutdown, TcpStream},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_secs(5);
const MAX_RETRY: Duration = Duration::from_secs(300);
// Leave room for the regular socket read timeout before RFC 2177's 29 minutes.
const RENEW: Duration = Duration::from_secs(25 * 60);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// Sync once to cover changes before IDLE started or during a disconnect.
    Connected,
    /// Schedule a sync. Multiple notifications can share a single sync.
    Changed,
    /// The listener will retry on its own.
    Reconnecting,
    /// Terminal. Use periodic sync for this server.
    Unsupported,
    /// Terminal. Suspend automatic checks until credentials are renewed.
    AuthFailed,
}

pub struct Listener {
    events: Receiver<Event>,
    stop: mpsc::Sender<()>,
    socket: Arc<Mutex<Option<TcpStream>>>,
}

struct Worker {
    events: SyncSender<Event>,
    stop: Receiver<()>,
    socket: Arc<Mutex<Option<TcpStream>>>,
}

impl Listener {
    pub fn start(account: Account) -> Self {
        let (listener, worker) = Self::pair();
        thread::spawn(move || {
            if !Endpoint::incoming(&account.imap).is_ok_and(|ep| ep.protocol == Protocol::Imap) {
                let _ = worker.events.send(Event::Unsupported);
            } else if account.password.is_empty() || account.validate().is_err() {
                let _ = worker.events.send(Event::AuthFailed);
            } else {
                worker.retry(RETRY, || {
                    let mut io = account.connect_imap()?;
                    worker.attach(&io.get_ref().sock)?;
                    watch(&mut io, &account, &worker.events, RENEW)
                });
            }
        });
        listener
    }

    fn pair() -> (Self, Worker) {
        // A pending Connected or Changed already requests a sync. Coalesce
        // further updates without letting a server fill an unbounded queue.
        let (tx, events) = mpsc::sync_channel(1);
        let (stop, rx) = mpsc::channel();
        let socket = Arc::new(Mutex::new(None));
        let worker = Worker {
            events: tx,
            stop: rx,
            socket: socket.clone(),
        };
        (
            Self {
                events,
                stop,
                socket,
            },
            worker,
        )
    }

    pub fn try_recv(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Wake a backoff wait or a blocking read without joining from the UI.
        let _ = self.stop.send(());
        if let Some(socket) = self.socket.lock().unwrap().take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

impl Worker {
    fn stopped(&self) -> bool {
        !matches!(self.stop.try_recv(), Err(TryRecvError::Empty))
    }

    fn attach(&self, socket: &TcpStream) -> Result<()> {
        let mut current = self.socket.lock().unwrap();
        // DNS, TCP and TLS setup may have finished after a profile change.
        // Check under the same lock as Drop before sending any credentials.
        if self.stopped() {
            return Err("Escucha IMAP cancelada".into());
        }
        *current = Some(socket.try_clone()?);
        Ok(())
    }

    fn retry(&self, initial: Duration, mut session: impl FnMut() -> Result<Event>) {
        let mut delay = initial;
        while !self.stopped() {
            let started = Instant::now();
            let event = match session() {
                Ok(terminal) => terminal,
                Err(e) if authentication_rejected(e.as_ref()) => Event::AuthFailed,
                Err(_) => Event::Reconnecting,
            };
            self.socket.lock().unwrap().take();
            if self.events.send(event).is_err() || event != Event::Reconnecting {
                break;
            }
            // A server that accepts IDLE and immediately closes must still
            // back off. Reset only after a sustained session.
            if started.elapsed() >= Duration::from_secs(60) {
                delay = initial;
            }
            if self.stop.recv_timeout(delay) != Err(RecvTimeoutError::Timeout) {
                break;
            }
            delay = (delay * 2).min(MAX_RETRY);
        }
    }
}

fn changed(row: &str) -> bool {
    let mut fields = row.split_ascii_whitespace();
    if fields.next() != Some("*") {
        return false;
    }
    match fields.next() {
        Some("VANISHED") => true,
        Some("OK") => fields.next() == Some("[UIDVALIDITY"),
        Some(n) if n.parse::<u32>().is_ok() => matches!(
            fields.next(),
            Some("EXISTS" | "RECENT" | "FETCH" | "EXPUNGE")
        ),
        _ => false,
    }
}

enum Phase {
    Starting,
    Active(Instant),
    Ending,
}

fn watch(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    events: &SyncSender<Event>,
    renew: Duration,
) -> Result<Event> {
    imap::authenticate(io, account)?;
    // Capabilities can change after authentication. IDLE is built in on a
    // rev2-only server. A dual-version server stays in rev1 until ENABLE.
    let caps = imap::capabilities(io, 2)?;
    let offers = |name| caps.iter().any(|c| c == name);
    if !offers("IDLE") && (!offers("IMAP4REV2") || offers("IMAP4REV1")) {
        let _ = command(io, "END LOGOUT");
        return Ok(Event::Unsupported);
    }
    imap::imap(io, 3, &Mailbox::INBOX.select(false))?;
    let mut tag = 4;
    loop {
        command(io, &format!("R{tag} IDLE"))?;
        let mut phase = Phase::Starting;
        let mut replies = 0;
        loop {
            if let Phase::Active(since) = phase {
                if since.elapsed() >= renew {
                    command(io, "DONE")?;
                    phase = Phase::Ending;
                    continue;
                }
                // Silence during IDLE is normal. Once any bytes arrive, a
                // timeout in the middle of a line must restart the connection.
                if let Err(e) = io.fill_buf() {
                    if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) {
                        continue;
                    }
                    return Err(e.into());
                }
            } else {
                replies += 1;
                if replies > 1024 {
                    return Err("Demasiadas respuestas durante la negociación de IDLE".into());
                }
            }
            let row = line(io, 65_536)?.to_ascii_uppercase();
            if matches!(phase, Phase::Starting) {
                if row == "+" || row.starts_with("+ ") {
                    phase = Phase::Active(Instant::now());
                    if tag == 4 {
                        events.send(Event::Connected)?;
                    }
                    continue;
                }
                if matches!(
                    row.strip_prefix(&format!("R{tag} "))
                        .and_then(|s| s.split_ascii_whitespace().next()),
                    Some("NO" | "BAD")
                ) {
                    return Ok(Event::Unsupported);
                }
            }
            if imap::done(&row, tag)? {
                if !matches!(phase, Phase::Ending) {
                    return Err("IDLE terminó antes de DONE".into());
                }
                break;
            }
            // Updates can arrive even before '+' and after DONE. Connected
            // already covers everything up to the first continuation.
            if !(tag == 4 && matches!(phase, Phase::Starting)) && changed(&row) {
                let _ = events.try_send(Event::Changed);
            }
        }
        tag += 1;
    }
}

#[cfg(test)]
mod tests;
