//! Loopback-only tests at the protocol boundary, after TLS and greeting.
use super::*;
use std::net::TcpListener;

const TIMEOUT: Duration = Duration::from_secs(3);
type Server = BufReader<TcpStream>;

fn account() -> Account {
    Account {
        email: "a@example.org".into(),
        imap: "127.0.0.1".into(),
        smtp: String::new(),
        oauth: false,
        password: "example".into(),
    }
}

fn sockets() -> (TcpStream, Server) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    for socket in [&client, &server] {
        socket.set_read_timeout(Some(TIMEOUT)).unwrap();
        socket.set_write_timeout(Some(TIMEOUT)).unwrap();
        socket.set_nodelay(true).unwrap();
    }
    (client, BufReader::new(server))
}

fn start(connections: Vec<TcpStream>, renew: Duration) -> (Listener, thread::JoinHandle<()>) {
    let (listener, worker) = Listener::pair();
    let task = thread::spawn(move || {
        let mut connections = connections.into_iter();
        worker.retry(Duration::from_millis(5), || {
            let client = connections.next().expect("unexpected reconnect");
            worker.attach(&client)?;
            watch(
                &mut BufReader::new(client),
                &account(),
                &worker.events,
                renew,
            )
        });
        assert!(connections.next().is_none());
    });
    (listener, task)
}

fn next(listener: &Listener) -> Event {
    listener.events.recv_timeout(TIMEOUT).unwrap()
}

fn expect(server: &mut Server, cmd: &str) {
    assert_eq!(line(server, 4096).unwrap(), cmd);
}

fn login(server: &mut Server) {
    expect(server, "R0 CAPABILITY");
    command(server, "* CAPABILITY IMAP4rev1 IDLE\r\nR0 OK").unwrap();
    expect(server, "R1 LOGIN \"a@example.org\" \"example\"");
}

fn capabilities(server: &mut Server, caps: &str) {
    login(server);
    command(server, "R1 OK").unwrap();
    expect(server, "R2 CAPABILITY");
    command(server, &format!("* CAPABILITY {caps}\r\nR2 OK")).unwrap();
}

fn idle(server: &mut Server) {
    capabilities(server, "IMAP4rev1 idle");
    expect(server, "R3 EXAMINE INBOX");
    command(server, "* 1 EXISTS\r\nR3 OK [READ-ONLY]").unwrap();
    expect(server, "R4 IDLE");
}

#[test]
fn read_only_notifications_are_coalesced_and_drop_interrupts_blocking_read() {
    let (client, mut server) = sockets();
    let (listener, task) = start(vec![client], RENEW);
    idle(&mut server);
    assert_eq!(listener.try_recv(), None);
    command(&mut server, "* 2 EXISTS\r\n+ idling").unwrap();
    assert_eq!(next(&listener), Event::Connected);
    for update in ["* 3 exists", "* 1 FETCH (FLAGS (\\Seen))", "* 2 EXPUNGE"] {
        command(&mut server, update).unwrap();
        assert_eq!(next(&listener), Event::Changed);
    }
    drop(listener);
    assert!(server.fill_buf().unwrap().is_empty());
    task.join().unwrap();
}

#[test]
fn renew_waits_for_done_confirmation_and_preserves_queued_updates() {
    let (client, mut server) = sockets();
    let (listener, task) = start(vec![client], Duration::ZERO);
    idle(&mut server);
    command(&mut server, "+").unwrap();
    assert_eq!(next(&listener), Event::Connected);
    expect(&mut server, "DONE");
    command(&mut server, "* 1 EXPUNGE\r\n* 0 EXISTS\r\nR4 OK done").unwrap();
    expect(&mut server, "R5 IDLE");
    assert_eq!(listener.try_recv(), Some(Event::Changed));
    assert_eq!(listener.try_recv(), None);
    command(&mut server, "* 1 EXISTS\r\n+ idling").unwrap();
    expect(&mut server, "DONE");
    assert_eq!(listener.try_recv(), Some(Event::Changed));
    command(&mut server, "* OK still here\r\nR5 OK done").unwrap();
    expect(&mut server, "R6 IDLE");
    assert_eq!(listener.try_recv(), None);
    command(&mut server, "R6 BAD unavailable").unwrap();
    assert_eq!(next(&listener), Event::Unsupported);
    task.join().unwrap();
}

#[test]
fn silence_allows_renewal_but_a_stalled_partial_line_aborts_the_session() {
    for (ending, renew) in [("", Duration::from_millis(10)), ("* 4 EX", TIMEOUT)] {
        let (client, mut server) = sockets();
        client
            .set_read_timeout(Some(Duration::from_millis(40)))
            .unwrap();
        // Send the script up front so the short timeout only applies while
        // waiting for an update or for the reply to DONE.
        write!(
            server.get_mut(),
            "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n* CAPABILITY IMAP4rev2\r\nR2 OK\r\nR3 OK\r\n+ idling\r\n{ending}"
        ).unwrap();
        let (listener, worker) = Listener::pair();
        let result = watch(
            &mut BufReader::new(client),
            &account(),
            &worker.events,
            renew,
        );
        assert!(result.is_err());
        assert_eq!(listener.try_recv(), Some(Event::Connected));
        let mut log = String::new();
        server.read_to_string(&mut log).unwrap();
        assert_eq!(log.ends_with("DONE\r\n"), ending.is_empty());
    }
}

#[test]
fn falls_back_without_idle_in_post_authentication_capabilities() {
    for caps in ["IMAP4rev1 XIDLE", "IMAP4rev1 IMAP4rev2"] {
        let (client, mut server) = sockets();
        let (listener, task) = start(vec![client], RENEW);
        capabilities(&mut server, caps);
        expect(&mut server, "END LOGOUT");
        assert_eq!(next(&listener), Event::Unsupported);
        task.join().unwrap();
    }
}

#[test]
fn bye_and_transport_loss_reconnect_but_rejected_password_stops() {
    let (a, mut first) = sockets();
    let (b, mut second) = sockets();
    let (c, mut third) = sockets();
    let (listener, task) = start(vec![a, b, c], RENEW);
    for (server, bye) in [(&mut first, true), (&mut second, false)] {
        idle(server);
        command(server, "+ idling").unwrap();
        assert_eq!(next(&listener), Event::Connected);
        if bye {
            command(server, "* BYE closing").unwrap();
        } else {
            server.get_ref().shutdown(Shutdown::Both).unwrap();
        }
        assert_eq!(next(&listener), Event::Reconnecting);
    }
    login(&mut third);
    command(&mut third, "R1 NO wrong password").unwrap();
    assert_eq!(next(&listener), Event::AuthFailed);
    task.join().unwrap();
}

#[test]
fn cancellation_during_backoff_or_setup_prevents_later_login() {
    let (listener, worker) = Listener::pair();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        worker.retry(MAX_RETRY, || Err("offline".into()));
        tx.send(()).unwrap();
    });
    assert_eq!(next(&listener), Event::Reconnecting);
    drop(listener);
    rx.recv_timeout(TIMEOUT).unwrap();

    let (listener, worker) = Listener::pair();
    let (client, _server) = sockets();
    drop(listener);
    assert!(worker.attach(&client).is_err());
}

#[test]
fn pop_and_missing_credentials_never_connect() {
    let mut pop = account();
    pop.imap.push_str(":995");
    assert_eq!(next(&Listener::start(pop)), Event::Unsupported);
    let mut locked = account();
    locked.password.clear();
    assert_eq!(next(&Listener::start(locked)), Event::AuthFailed);
}
