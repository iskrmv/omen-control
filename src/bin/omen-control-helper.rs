//! Root side of fan control on Linux. Started through polkit, spoken to over
//! stdin, and deliberately small: it can write three hwmon files and nothing
//! else, takes no arguments and reads no environment.
//!
//! The kernel driver keeps manual speeds alive forever, so this program has to
//! make sure that fans never stay manual without the app:
//!   - the app closes or crashes: stdin ends
//!   - the app hangs: no message for `SILENCE`
//!   - one process is killed: there are two, and each releases the fans when
//!     the other or the app is gone

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    use omen_core::hwmon::{sys, Device, Writer};

    let Some(device) = Device::find(&sys()) else {
        println!("error the hp-wmi driver offers no fan control on this laptop");
        std::process::exit(1);
    };
    let writer = Writer::new(device);
    // SAFETY: no threads exist yet.
    let child = unsafe { libc::fork() };
    if child == 0 {
        serve(&writer);
        release(&writer); // in case the parent is gone
        std::process::exit(0);
    }
    if child < 0 {
        println!("error the helper could not start");
        std::process::exit(1);
    }
    unsafe {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, libc::SIG_IGN);
        }
        let mut status = 0;
        while libc::waitpid(child, &mut status, 0) < 0 && *libc::__errno_location() == libc::EINTR {}
    }
    release(&writer);
}

#[cfg(target_os = "linux")]
fn serve(writer: &omen_core::hwmon::Writer) {
    use std::io::{BufRead, Write};
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::Duration;

    /// The app sends something at least every 30 seconds while it controls the fans.
    const SILENCE: Duration = Duration::from_secs(100);

    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut out = std::io::stdout();
    let mut say = move |text: &str| writeln!(out, "{text}").and_then(|_| out.flush()).is_ok();
    if !say("ready") {
        return;
    }
    let mut manual = false;
    loop {
        match rx.recv_timeout(SILENCE) {
            Ok(line) => {
                let result = writer.run(&line);
                manual = !line.starts_with("auto") || result.is_err();
                let reply = result.map_or_else(|e| format!("error {}", e.replace('\n', " ")), |_| "ok".into());
                if !say(&reply) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) if manual => {
                release(writer);
                manual = false;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(target_os = "linux")]
fn release(writer: &omen_core::hwmon::Writer) {
    for _ in 0..5 {
        if writer.run("auto").is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}
