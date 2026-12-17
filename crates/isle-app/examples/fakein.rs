//! UI test driver through KWin fake input (logical px). Example:
//! `cargo run -p isle-app --example fakein -- move 1340 18 click sleep 500 key 1`
//! Steps: move X Y | click [left|right|middle] | press | release | key CODE | ctrl CODE | meta CODE | scroll DY | sleep MS
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;
struct S;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for S {
    fn event(
        _: &mut S,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<S>,
    ) {
    }
}
impl Dispatch<OrgKdeKwinFakeInput, ()> for S {
    fn event(
        _: &mut S,
        _: &OrgKdeKwinFakeInput,
        _: <OrgKdeKwinFakeInput as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<S>,
    ) {
    }
}
fn main() {
    let conn = Connection::connect_to_env().unwrap();
    let (globals, mut q) = registry_queue_init::<S>(&conn).unwrap();
    let qh = q.handle();
    let fi: OrgKdeKwinFakeInput = globals.bind(&qh, 4..=5, ()).expect("fake input");
    fi.authenticate("isle-test".into(), "UI test".into());
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let flush = |q: &mut wayland_client::EventQueue<S>| {
        q.roundtrip(&mut S).unwrap();
    };
    while i < a.len() {
        match a[i].as_str() {
            "move" => {
                fi.pointer_motion_absolute(a[i + 1].parse().unwrap(), a[i + 2].parse().unwrap());
                i += 3;
            }
            "click" => {
                let b = match a.get(i + 1).map(|s| s.as_str()) {
                    Some("right") => {
                        i += 1;
                        0x111
                    }
                    Some("middle") => {
                        i += 1;
                        0x112
                    }
                    Some("left") => {
                        i += 1;
                        0x110
                    }
                    _ => 0x110,
                };
                fi.button(b, 1);
                flush(&mut q);
                std::thread::sleep(std::time::Duration::from_millis(60));
                fi.button(b, 0);
                i += 1;
            }
            // With Meta held.
            "meta" => {
                let k = a[i + 1].parse().unwrap();
                for (key, state) in [(125, 1), (k, 1), (k, 0), (125, 0)] {
                    fi.keyboard_key(key, state);
                    flush(&mut q);
                }
                i += 2;
            }
            // With Ctrl held.
            "ctrl" => {
                let k = a[i + 1].parse().unwrap();
                for (key, state) in [(29, 1), (k, 1), (k, 0), (29, 0)] {
                    fi.keyboard_key(key, state);
                }
                i += 2;
            }
            "press" | "release" => {
                fi.button(0x110, (a[i] == "press") as u32);
                i += 1;
            }
            "key" => {
                let k = a[i + 1].parse().unwrap();
                fi.keyboard_key(k, 1);
                flush(&mut q);
                fi.keyboard_key(k, 0);
                i += 2;
            }
            "scroll" => {
                fi.axis(0, a[i + 1].parse().unwrap());
                i += 2;
            }
            "sleep" => {
                flush(&mut q);
                std::thread::sleep(std::time::Duration::from_millis(a[i + 1].parse().unwrap()));
                i += 2;
            }
            x => panic!("bad arg {x}"),
        }
        flush(&mut q);
    }
}
