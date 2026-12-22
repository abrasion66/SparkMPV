use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

enum InhibitCmd {
    Set(bool),
    Shutdown,
}

/// Non-blocking Linux sleep/screensaver inhibitor backed by D-Bus (`zbus`).
///
/// Acquires both `org.freedesktop.ScreenSaver.Inhibit` (session bus) and
/// `org.freedesktop.login1.Manager.Inhibit("idle", ...)` (system bus) when playback
/// is active, and releases both automatically when paused, stopped, or dropped.
pub struct Inhibitor {
    tx: mpsc::Sender<InhibitCmd>,
    active: Arc<AtomicBool>,
}

impl Inhibitor {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<InhibitCmd>();
        let active = Arc::new(AtomicBool::new(false));
        thread::spawn(move || {
            let mut ss_conn: Option<zbus::blocking::Connection> = None;
            let mut ss_cookie: Option<u32> = None;
            let mut login_fd: Option<zbus::zvariant::OwnedFd> = None;
            let mut currently_active = false;

            while let Ok(cmd) = rx.recv() {
                match cmd {
                    InhibitCmd::Set(want) => {
                        if want == currently_active {
                            continue;
                        }
                        if want {
                            acquire(&mut ss_conn, &mut ss_cookie, &mut login_fd);
                            currently_active = true;
                        } else {
                            release(&mut ss_conn, &mut ss_cookie, &mut login_fd);
                            currently_active = false;
                        }
                    }
                    InhibitCmd::Shutdown => {
                        if currently_active {
                            release(&mut ss_conn, &mut ss_cookie, &mut login_fd);
                        }
                        break;
                    }
                }
            }
        });

        Self { tx, active }
    }

    /// Updates inhibitor state only when transitioning between active and inactive.
    pub fn set_active(&self, active: bool) {
        let prev = self.active.swap(active, Ordering::SeqCst);
        if prev != active {
            let _ = self.tx.send(InhibitCmd::Set(active));
        }
    }
}

impl Drop for Inhibitor {
    fn drop(&mut self) {
        let _ = self.tx.send(InhibitCmd::Shutdown);
    }
}

fn acquire(
    ss_conn: &mut Option<zbus::blocking::Connection>,
    ss_cookie: &mut Option<u32>,
    login_fd: &mut Option<zbus::zvariant::OwnedFd>,
) {
    if ss_cookie.is_none() {
        if ss_conn.is_none() {
            *ss_conn = zbus::blocking::Connection::session().ok();
        }
        if let Some(conn) = ss_conn.as_ref()
            && let Ok(reply) = conn.call_method(
                Some("org.freedesktop.ScreenSaver"),
                "/org/freedesktop/ScreenSaver",
                Some("org.freedesktop.ScreenSaver"),
                "Inhibit",
                &("SparkMPV", "Media playback"),
            )
            && let Ok(cookie) = reply.body().deserialize::<u32>()
        {
            *ss_cookie = Some(cookie);
        }
    }

    if login_fd.is_none()
        && let Ok(sys_conn) = zbus::blocking::Connection::system()
        && let Ok(reply) = sys_conn.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &("idle", "SparkMPV", "Media playback", "block"),
        )
        && let Ok(fd) = reply.body().deserialize::<zbus::zvariant::OwnedFd>()
    {
        *login_fd = Some(fd);
    }
}

fn release(
    ss_conn: &mut Option<zbus::blocking::Connection>,
    ss_cookie: &mut Option<u32>,
    login_fd: &mut Option<zbus::zvariant::OwnedFd>,
) {
    if let Some(cookie) = ss_cookie.take()
        && let Some(conn) = ss_conn.as_ref()
    {
        let _ = conn.call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "UnInhibit",
            &(cookie,),
        );
    }
    // Dropping OwnedFd immediately releases the systemd-logind idle lock.
    *login_fd = None;
}
