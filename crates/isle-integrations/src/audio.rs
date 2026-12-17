use crate::events::{EventSink, SystemEvent};
use libpulse_binding::callbacks::ListResult;
use libpulse_binding::context::subscribe::{Facility, InterestMaskSet, Operation};
use libpulse_binding::context::{Context, FlagSet, State};
use libpulse_binding::mainloop::api::Mainloop as MainloopApiTrait;
use libpulse_binding::mainloop::events::io::FlagSet as IoFlagSet;
use libpulse_binding::mainloop::standard::{IterateResult, Mainloop};
use libpulse_binding::proplist::properties;
use libpulse_binding::volume::{ChannelVolumes, Volume};
use std::cell::RefCell;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub enum AudioCommand {
    AdjustVolume(i32),
    /// Sets the default sink volume (Control tab slider); unmutes above 0 %.
    SetVolume(u8),
    /// Makes this sink (by PulseAudio name) the default output.
    SetDefaultSink(String),
    ToggleMute,
    /// Mutes or unmutes the microphones in use (the default one if none is).
    ToggleMicMute,
}

#[derive(Clone)]
pub struct AudioController {
    tx: Sender<AudioCommand>,
    wake_tx: Option<Arc<Mutex<UnixStream>>>,
}

impl AudioController {
    fn send_cmd(&self, cmd: AudioCommand) {
        if self.tx.send(cmd).is_ok()
            && let Some(wake) = &self.wake_tx
            && let Ok(mut sock) = wake.lock()
        {
            let _ = sock.write(&[1u8]);
        }
    }

    pub fn adjust_volume(&self, delta_percent: i32) {
        self.send_cmd(AudioCommand::AdjustVolume(delta_percent));
    }

    pub fn set_volume(&self, percent: u8) {
        self.send_cmd(AudioCommand::SetVolume(percent.min(100)));
    }

    pub fn set_default_sink(&self, name: String) {
        self.send_cmd(AudioCommand::SetDefaultSink(name));
    }

    pub fn toggle_mute(&self) {
        self.send_cmd(AudioCommand::ToggleMute);
    }

    pub fn toggle_mic_mute(&self) {
        self.send_cmd(AudioCommand::ToggleMicMute);
    }
}

#[derive(Default)]
struct AudioSnapshot {
    /// Output devices (name, description) and the default sink, as last reported.
    last_outputs: Option<(Vec<(String, String)>, String)>,
    default_sink: String,
    default_source: String,
    initialized_volume: bool,
    last_volume: Option<(u8, bool)>,
    source_muted: bool,
    last_effective_mic_muted: Option<bool>,
    monitor_sources: HashSet<u32>,
    pending_monitor_sources: HashSet<u32>,
    muted_sources: HashSet<u32>,
    last_mic_app: Option<String>,
    mic_streams: Vec<MicStream>,
    pending_mic_streams: Vec<MicStream>,
}

/// An app recording from a microphone.
#[derive(Debug, Clone, PartialEq)]
struct MicStream {
    index: u32,
    source: u32,
    app: String,
    /// Muted itself, whatever its source.
    muted: bool,
}

impl AudioSnapshot {
    /// What the apps in a call get, from the microphone each one really uses; without
    /// any, the default microphone.
    fn mic_muted(&self) -> bool {
        if self.mic_streams.is_empty() {
            return self.source_muted;
        }
        self.mic_streams.iter().all(|s| self.silent(s))
    }

    fn silent(&self, stream: &MicStream) -> bool {
        stream.muted || self.muted_sources.contains(&stream.source)
    }

    /// The event to send if the microphone was just muted or unmuted.
    fn mic_mute_change(&mut self) -> Option<SystemEvent> {
        let muted = self.mic_muted();
        let before = self.last_effective_mic_muted.replace(muted);
        (before != Some(muted)).then_some(SystemEvent::MicMute {
            muted,
            show_osd: before.is_some(),
        })
    }
}

/// Starts an event-driven PipeWire-Pulse audio listener on a dedicated background thread.
/// Emits Volume/Mute OSD events, microphone mute OSD events, and real microphone activity updates.
pub fn spawn_audio_monitor(sink: EventSink) -> AudioController {
    let (tx, rx) = mpsc::channel::<AudioCommand>();
    let (wake_rx, wake_tx) = match UnixStream::pair() {
        Ok((r, w)) => {
            let _ = r.set_nonblocking(true);
            let _ = w.set_nonblocking(true);
            (Some(r), Some(Arc::new(Mutex::new(w))))
        }
        Err(_) => (None, None),
    };

    thread::Builder::new()
        .name("isle-audio".to_string())
        .spawn(move || {
            run_audio_loop(sink, rx, wake_rx);
        })
        .expect("failed to spawn isle-audio thread");

    AudioController { tx, wake_tx }
}

fn run_audio_loop(
    sink: EventSink,
    cmd_rx: Receiver<AudioCommand>,
    mut wake_rx: Option<UnixStream>,
) {
    loop {
        if let Err(err) = run_single_connection(&sink, &cmd_rx, wake_rx.as_mut()) {
            warn!("audio monitor disconnected ({err}); retrying in 3s");
        }
        thread::sleep(Duration::from_secs(3));
    }
}

fn run_single_connection(
    sink: &EventSink,
    cmd_rx: &Receiver<AudioCommand>,
    wake_rx: Option<&mut UnixStream>,
) -> Result<(), String> {
    let mut mainloop = Mainloop::new().ok_or("failed to create pulse mainloop")?;
    let mut context = Context::new(&mainloop, "isle").ok_or("failed to create pulse context")?;
    context
        .connect(None, FlagSet::NOFLAGS, None)
        .map_err(|e| format!("pulse connect failed: {e}"))?;

    // Register non-blocking wakeup socket on the PulseAudio mainloop so `iterate(true)`
    // sleeps with 0 wakeups/sec when idle and still wakes immediately on AudioCommand.
    let _wake_io = wake_rx.and_then(|sock| {
        let fd = sock.as_raw_fd();
        let reader = sock.try_clone().ok()?;
        let _ = reader.set_nonblocking(true);
        let reader_cell = RefCell::new(reader);
        mainloop.new_io_event(
            fd,
            IoFlagSet::INPUT,
            Box::new(move |_, _, _| {
                let mut buf = [0u8; 64];
                let mut r = reader_cell.borrow_mut();
                while matches!(r.read(&mut buf), Ok(n) if n > 0) {}
            }),
        )
    });

    // Wait for Ready state
    loop {
        match mainloop.iterate(true) {
            IterateResult::Success(_) => {}
            IterateResult::Quit(_) | IterateResult::Err(_) => {
                return Err("mainloop ended during connect".to_string());
            }
        }
        match context.get_state() {
            State::Ready => break,
            State::Failed | State::Terminated => {
                return Err("pulse context failed to connect".to_string());
            }
            _ => {}
        }
    }

    info!("connected to PipeWire audio (pulse compatibility)");

    let state = Rc::new(RefCell::new(AudioSnapshot::default()));
    // (sink, source, mic_streams)
    let refresh_needed = Rc::new(RefCell::new((true, true, true)));

    let refresh_sub = Rc::clone(&refresh_needed);
    context.set_subscribe_callback(Some(Box::new(move |facility, operation, _idx| {
        match (facility, operation) {
            (
                Some(Facility::Sink),
                Some(Operation::Changed | Operation::New | Operation::Removed),
            ) => {
                refresh_sub.borrow_mut().0 = true;
            }
            (
                Some(Facility::Source),
                Some(Operation::Changed | Operation::New | Operation::Removed),
            ) => {
                let mut f = refresh_sub.borrow_mut();
                f.1 = true;
                f.2 = true;
            }
            (
                Some(Facility::Server),
                Some(Operation::Changed | Operation::New | Operation::Removed),
            ) => {
                let mut f = refresh_sub.borrow_mut();
                f.0 = true;
                f.1 = true;
                f.2 = true;
            }
            (
                Some(Facility::SourceOutput),
                Some(Operation::Changed | Operation::New | Operation::Removed),
            ) => {
                refresh_sub.borrow_mut().2 = true;
            }
            _ => {}
        }
    })));

    context.subscribe(
        InterestMaskSet::SINK
            | InterestMaskSet::SOURCE
            | InterestMaskSet::SERVER
            | InterestMaskSet::SOURCE_OUTPUT,
        |ok| {
            if !ok {
                warn!("pulse subscribe failed");
            }
        },
    );

    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            apply_audio_command(&mut context, &state, sink, cmd);
        }

        let (want_sink, want_source, want_mic) = {
            let mut flags = refresh_needed.borrow_mut();
            let triple = *flags;
            *flags = (false, false, false);
            triple
        };

        if want_sink || want_source {
            query_server_and_devices(
                &context,
                Rc::clone(&state),
                sink.clone(),
                want_sink,
                want_source,
            );
        }
        if want_mic && !want_source {
            query_mic_streams(&context, Rc::clone(&state), sink.clone());
        }

        // True event-driven blocking poll (0 wakeups/s when idle); wakes on PipeWire events or wakeup socket.
        match mainloop.iterate(true) {
            IterateResult::Success(_) => {
                // Coalesce burst events already queued in the socket before issuing introspection queries.
                while matches!(mainloop.iterate(false), IterateResult::Success(n) if n > 0) {}
            }
            IterateResult::Quit(_) | IterateResult::Err(_) => {
                return Err("pulse mainloop exited".to_string());
            }
        }

        match context.get_state() {
            State::Failed | State::Terminated => {
                return Err("pulse server disconnected".to_string());
            }
            _ => {}
        }
    }
}

fn query_server_and_devices(
    context: &Context,
    state: Rc<RefCell<AudioSnapshot>>,
    sink: EventSink,
    want_sink: bool,
    want_source: bool,
) {
    let intro = context.introspect();
    let intro_sink = context.introspect();
    let intro_sources = context.introspect();
    let intro_streams = Rc::new(context.introspect());
    let intro_outputs = context.introspect();

    intro.get_server_info(move |server_info| {
        if let Some(name) = server_info.default_sink_name.as_deref() {
            state.borrow_mut().default_sink = name.to_string();
        }
        if let Some(name) = server_info.default_source_name.as_deref() {
            state.borrow_mut().default_source = name.to_string();
        }

        if want_sink {
            // Output list for the Control tab's device switcher (sent only when it changes).
            let found: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
            let state_out = Rc::clone(&state);
            let event_sink = sink.clone();
            intro_outputs.get_sink_info_list(move |res| match res {
                ListResult::Item(info) => {
                    if let Some(name) = info.name.as_deref() {
                        let desc = info.description.as_deref().unwrap_or(name);
                        found
                            .borrow_mut()
                            .push((name.to_string(), desc.to_string()));
                    }
                }
                ListResult::End => {
                    let outputs = std::mem::take(&mut *found.borrow_mut());
                    let mut st = state_out.borrow_mut();
                    let current = Some((outputs, st.default_sink.clone()));
                    if st.last_outputs != current {
                        st.last_outputs = current.clone();
                        drop(st);
                        if let Some((outputs, default)) = current {
                            event_sink(SystemEvent::AudioOutputs { outputs, default });
                        }
                    }
                }
                ListResult::Error => {}
            });

            let sink_name = state.borrow().default_sink.clone();
            if !sink_name.is_empty() {
                let state_vol = Rc::clone(&state);
                let event_sink = sink.clone();
                intro_sink.get_sink_info_by_name(&sink_name, move |res| {
                    if let ListResult::Item(info) = res {
                        let avg = info.volume.avg();
                        let pct = ((avg.0 as f64 / Volume::NORMAL.0 as f64) * 100.0)
                            .round()
                            .clamp(0.0, 150.0) as u8;
                        let muted = info.mute;

                        let mut st = state_vol.borrow_mut();
                        let show_osd =
                            st.initialized_volume && st.last_volume != Some((pct, muted));
                        let changed = st.last_volume != Some((pct, muted));
                        st.initialized_volume = true;
                        st.last_volume = Some((pct, muted));
                        drop(st);

                        if changed {
                            debug!(
                                percent = pct,
                                muted, show_osd, "pipewire sink volume update"
                            );
                            event_sink(SystemEvent::Volume {
                                percent: pct,
                                muted,
                                show_osd,
                            });
                        }
                    }
                });
            }
        }

        if want_source {
            state.borrow_mut().pending_monitor_sources.clear();
            let default_src = state.borrow().default_source.clone();
            let state_src = Rc::clone(&state);
            let event_sink = sink.clone();
            let intro_streams_cb = Rc::clone(&intro_streams);
            let default_found_cb = RefCell::new(None::<bool>);
            let muted_found = RefCell::new(HashSet::new());

            intro_sources.get_source_info_list(move |res| match res {
                ListResult::Item(info) => {
                    let name = info.name.as_deref().unwrap_or_default();
                    let is_monitor = info.monitor_of_sink.is_some() || name.ends_with(".monitor");
                    if is_monitor {
                        state_src
                            .borrow_mut()
                            .pending_monitor_sources
                            .insert(info.index);
                    }
                    let muted = info.mute || info.volume.avg().0 == 0;
                    if muted {
                        muted_found.borrow_mut().insert(info.index);
                    }
                    if name == default_src && !is_monitor {
                        *default_found_cb.borrow_mut() = Some(muted);
                    }
                }
                ListResult::End => {
                    let mut st = state_src.borrow_mut();
                    st.monitor_sources = std::mem::take(&mut st.pending_monitor_sources);
                    if let Some(src_muted) = *default_found_cb.borrow() {
                        st.source_muted = src_muted;
                    }
                    st.muted_sources = std::mem::take(&mut *muted_found.borrow_mut());
                    drop(st);

                    // Re-scan active mic streams now that monitor_sources is fresh.
                    query_mic_streams_with_intro(
                        &intro_streams_cb,
                        Rc::clone(&state_src),
                        event_sink.clone(),
                    );
                }
                ListResult::Error => {}
            });
        }
    });
}

fn query_mic_streams(context: &Context, state: Rc<RefCell<AudioSnapshot>>, sink: EventSink) {
    let intro = context.introspect();
    query_mic_streams_with_intro(&intro, state, sink);
}

fn query_mic_streams_with_intro(
    intro: &libpulse_binding::context::introspect::Introspector,
    state: Rc<RefCell<AudioSnapshot>>,
    sink: EventSink,
) {
    state.borrow_mut().pending_mic_streams.clear();

    intro.get_source_output_info_list(move |res| match res {
        ListResult::Item(info) => {
            if info.corked {
                return;
            }
            // Ignore desktop/speaker audio captures (*.monitor sources, e.g. OBS Desktop Audio, visualizers)
            if state.borrow().monitor_sources.contains(&info.source) {
                return;
            }
            // Ignore peak-detect / volume-meter clients (pavucontrol, Plasma mixer, Punchi spectrum)
            let media_role = info
                .proplist
                .get_str(properties::MEDIA_ROLE)
                .unwrap_or_default();
            let app_id = info
                .proplist
                .get_str(properties::APPLICATION_ID)
                .unwrap_or_default();
            let app_name = info
                .proplist
                .get_str(properties::APPLICATION_NAME)
                .or_else(|| info.name.as_deref().map(ToString::to_string))
                .unwrap_or_else(|| "Micrófono".to_string());

            // Electron apps only say "WEBRTC VoiceEngine"; Chromium adds " input".
            let app_name = match info
                .proplist
                .get_str(properties::APPLICATION_PROCESS_BINARY)
            {
                Some(binary) if app_name.starts_with("WEBRTC") => binary,
                _ => app_name.trim_end_matches(" input").to_string(),
            };

            let lower = app_name.to_ascii_lowercase();
            let is_meter = media_role == "abstract"
                || app_id.contains("pavucontrol")
                || app_id.contains("VolumeControl")
                || lower.contains("peak detect")
                || lower.contains("spectrum")
                || lower.contains("punchi")
                || lower.contains("cava");

            if !is_meter {
                state.borrow_mut().pending_mic_streams.push(MicStream {
                    index: info.index,
                    source: info.source,
                    app: app_name,
                    muted: info.mute || info.volume.avg().0 == 0,
                });
            }
        }
        ListResult::End => {
            let mut st = state.borrow_mut();
            st.mic_streams = std::mem::take(&mut st.pending_mic_streams);
            // Prefer showing an actively unmuted mic app first; if all streams are muted, keep first app
            let heard = st.mic_streams.iter().find(|s| !st.silent(s));
            let active = heard
                .or_else(|| st.mic_streams.first())
                .map(|s| s.app.clone());
            let app_changed = st.last_mic_app != active;
            if app_changed {
                st.last_mic_app = active.clone();
            }
            let mute_change = st.mic_mute_change();
            drop(st);

            if app_changed {
                debug!(?active, "active microphone state changed");
                sink(SystemEvent::MicActive(active));
            }
            if let Some(event) = mute_change {
                debug!(?event, "microphone mute state changed");
                sink(event);
            }
        }
        ListResult::Error => {}
    });
}

fn apply_audio_command(
    context: &mut Context,
    state: &Rc<RefCell<AudioSnapshot>>,
    sink: &EventSink,
    cmd: AudioCommand,
) {
    let mut intro = context.introspect();
    match cmd {
        AudioCommand::ToggleMute => {
            let sink_name = state.borrow().default_sink.clone();
            if sink_name.is_empty() {
                return;
            }
            let next_mute = !state.borrow().last_volume.map(|(_, m)| m).unwrap_or(false);
            intro.set_sink_mute_by_name(&sink_name, next_mute, None);
        }
        AudioCommand::ToggleMicMute => {
            let st = state.borrow();
            let mute = !st.mic_muted();
            if st.mic_streams.is_empty() && !st.default_source.is_empty() {
                intro.set_source_mute_by_name(&st.default_source, mute, None);
            }
            for stream in &st.mic_streams {
                intro.set_source_mute_by_index(stream.source, mute, None);
                // Never mute the stream itself: PipeWire would remember it for the next call.
                if !mute && stream.muted {
                    intro.set_source_output_mute(stream.index, false, None);
                }
            }
        }
        AudioCommand::AdjustVolume(delta) => {
            let sink_name = state.borrow().default_sink.clone();
            if sink_name.is_empty() {
                return;
            }
            let sink_name_clone = sink_name.clone();
            let mut intro_set = context.introspect();
            let event_sink = sink.clone();
            intro.get_sink_info_by_name(&sink_name, move |res| {
                if let ListResult::Item(info) = res {
                    let current_pct = ((info.volume.avg().0 as f64 / Volume::NORMAL.0 as f64)
                        * 100.0)
                        .round() as i32;
                    let target_pct = (current_pct + delta).clamp(0, 100) as u8;
                    let unmute = info.mute && delta > 0;
                    let muted = if unmute { false } else { info.mute };

                    if target_pct as i32 != current_pct || unmute {
                        let raw =
                            ((target_pct as f64 / 100.0) * Volume::NORMAL.0 as f64).round() as u32;
                        let mut vols = ChannelVolumes::default();
                        vols.set(info.volume.len(), Volume(raw));
                        intro_set.set_sink_volume_by_name(&sink_name_clone, &vols, None);
                        if unmute {
                            intro_set.set_sink_mute_by_name(&sink_name_clone, false, None);
                        }
                    }
                    event_sink(SystemEvent::Volume {
                        percent: target_pct,
                        muted,
                        show_osd: true,
                    });
                }
            });
        }
        AudioCommand::SetDefaultSink(name) => {
            context.set_default_sink(&name, |_| {});
        }
        AudioCommand::SetVolume(percent) => {
            let sink_name = state.borrow().default_sink.clone();
            if sink_name.is_empty() {
                return;
            }
            let mut intro_set = context.introspect();
            intro.get_sink_info_by_name(&sink_name.clone(), move |res| {
                if let ListResult::Item(info) = res {
                    let raw = ((percent as f64 / 100.0) * Volume::NORMAL.0 as f64).round() as u32;
                    let mut vols = ChannelVolumes::default();
                    vols.set(info.volume.len(), Volume(raw));
                    intro_set.set_sink_volume_by_name(&sink_name, &vols, None);
                    if info.mute && percent > 0 {
                        intro_set.set_sink_mute_by_name(&sink_name, false, None);
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mute_follows_the_microphone_in_use() {
        let stream = |source, muted| MicStream {
            index: 1,
            source,
            app: "Firefox".into(),
            muted,
        };
        let osd = |change| match change {
            Some(SystemEvent::MicMute { muted, show_osd }) => Some((muted, show_osd)),
            _ => None,
        };
        // The default microphone is muted, but the call uses another one.
        let mut st = AudioSnapshot {
            source_muted: true,
            muted_sources: HashSet::from([1]),
            ..Default::default()
        };
        assert_eq!(osd(st.mic_mute_change()), Some((true, false)));
        st.mic_streams = vec![stream(2, false)];
        assert_eq!(osd(st.mic_mute_change()), Some((false, true)));
        assert_eq!(osd(st.mic_mute_change()), None);
        // One app still hears.
        st.mic_streams = vec![stream(1, false), stream(2, false)];
        assert!(!st.mic_muted());
        st.mic_streams = vec![stream(1, false), stream(2, true)];
        assert!(st.mic_muted());
    }
}
