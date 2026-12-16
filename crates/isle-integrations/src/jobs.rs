//! Progress of file copies and other KIO jobs (Dolphin, the browser integration…): the
//! `org.kde.JobViewServerV2` service that Plasma's notification applet provides, served
//! only when nobody owns it. Without it every app falls back to its own progress window.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use isle_core::{Job, JobOp};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use tracing::{debug, info, warn};
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, ObjectServer, interface};

/// The service the job views live in, and the one KIO asks whether to use them.
const NAMES: [&str; 2] = ["org.kde.JobViewServer", "org.kde.kuiserver"];
const PATH: &str = "/JobViewServer";
/// `KJob::KilledJobError`: the user cancelled it.
const KILLED: u32 = 1;
/// `KJob::Capability` bits.
const KILLABLE: i32 = 1;
const SUSPENDABLE: i32 = 2;

const SKWIR: &str = "application://org.skwir.skwir.desktop";

static CONN: OnceLock<Connection> = OnceLock::new();

#[derive(Default)]
struct Jobs {
    last_id: u32,
    /// Job and the D-Bus client that owns it.
    live: BTreeMap<u32, (String, Job)>,
    /// Clients already watched for leaving the bus.
    watched: HashSet<String>,
}

type Shared = Arc<Mutex<Jobs>>;

struct Server {
    jobs: Shared,
    sink: EventSink,
}

struct View {
    id: u32,
    jobs: Shared,
    sink: EventSink,
}

fn job_path(id: u32) -> String {
    format!("/org/kde/notificationmanager/jobs/JobView_{id}")
}

fn text(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let value: &str = props.get(key)?.downcast_ref().ok()?;
    Some(crate::power::clean_notification_text(value)).filter(|s| !s.is_empty())
}

/// Applies an `update` to `job`; true when something isle shows changed.
fn merge(job: &mut Job, props: &HashMap<String, OwnedValue>) -> bool {
    let before = job.clone();
    if let Some(title) = text(props, "title") {
        job.title = title;
    }
    // What is being copied; the second line is where to.
    if let Some(path) = text(props, "descriptionValue1") {
        let name = path.trim_end_matches('/').rsplit('/').next();
        job.detail = name.unwrap_or(&path).to_string();
    }
    if let Some(url) = text(props, "destUrl").filter(|u| u.starts_with("file://")) {
        job.dest = Some(url);
    }
    if let Some(percent) = props.get("percent").and_then(|v| u32::try_from(v).ok()) {
        job.percent = percent.min(100) as u8;
    }
    if let Some(suspended) = props.get("suspended").and_then(|v| bool::try_from(v).ok()) {
        job.suspended = suspended;
    }
    *job != before
}

impl View {
    fn update_job(&self, props: &HashMap<String, OwnedValue>) {
        let changed = {
            let mut jobs = self.jobs.lock().unwrap();
            let Some((_, job)) = jobs.live.get_mut(&self.id) else {
                return;
            };
            merge(job, props).then(|| job.clone())
        };
        if let Some(job) = changed {
            (self.sink)(SystemEvent::Job(job));
        }
    }
}

#[interface(name = "org.kde.JobViewV3")]
impl View {
    #[zbus(name = "update")]
    fn update(&self, properties: HashMap<String, OwnedValue>) {
        debug!(id = self.id, ?properties, "job update");
        self.update_job(&properties);
    }

    #[zbus(name = "terminate")]
    async fn terminate(
        &self,
        error_code: u32,
        error_message: String,
        hints: HashMap<String, OwnedValue>,
        #[zbus(object_server)] server: &ObjectServer,
    ) {
        self.update_job(&hints);
        let ended = self.jobs.lock().unwrap().live.remove(&self.id).is_some();
        if ended {
            (self.sink)(SystemEvent::JobEnded {
                id: self.id,
                cancelled: error_code == KILLED,
                error: (error_code > KILLED)
                    .then(|| crate::power::clean_notification_text(&error_message)),
            });
        }
        let _ = server.remove::<View, _>(job_path(self.id)).await;
    }

    #[zbus(signal, name = "cancelRequested")]
    async fn cancel_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal, name = "suspendRequested")]
    async fn suspend_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal, name = "resumeRequested")]
    async fn resume_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

#[interface(name = "org.kde.JobViewServerV2")]
impl Server {
    #[zbus(name = "requestView")]
    async fn request_view(
        &self,
        desktop_entry: String,
        capabilities: i32,
        hints: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        debug!(desktop_entry, capabilities, ?hints, "job");
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let (job, watch) = {
            let mut jobs = self.jobs.lock().unwrap();
            jobs.last_id += 1;
            let mut job = Job {
                id: jobs.last_id,
                can_cancel: capabilities & KILLABLE != 0,
                can_suspend: capabilities & SUSPENDABLE != 0,
                ..Default::default()
            };
            merge(&mut job, &hints);
            jobs.live.insert(job.id, (sender.clone(), job.clone()));
            (job, jobs.watched.insert(sender.clone()))
        };
        let path = job_path(job.id);
        let view = View {
            id: job.id,
            jobs: self.jobs.clone(),
            sink: self.sink.clone(),
        };
        server.at(path.as_str(), view).await?;
        (self.sink)(SystemEvent::Job(job));
        if watch {
            let watch = watch_client(conn.clone(), sender, self.jobs.clone(), self.sink.clone());
            tokio::spawn(watch);
        }
        OwnedObjectPath::try_from(path).map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
    }
}

struct KuiServer;

#[interface(name = "org.kde.kuiserver")]
impl KuiServer {
    /// False: apps need no progress window of their own.
    #[zbus(name = "requiresJobTracker")]
    fn requires_job_tracker(&self) -> bool {
        false
    }
    #[zbus(signal, name = "requiresJobTrackerChanged")]
    async fn requires_job_tracker_changed(
        emitter: &SignalEmitter<'_>,
        required: bool,
    ) -> zbus::Result<()>;
}

/// Ends the jobs of a client that left the bus (closed or crashed) without saying so.
async fn watch_client(conn: Connection, client: String, jobs: Shared, sink: EventSink) {
    let Ok(dbus) = DBusProxy::new(&conn).await else {
        return;
    };
    let args = [(0, client.as_str()), (2, "")];
    if let Ok(mut gone) = dbus.receive_name_owner_changed_with_args(&args).await {
        gone.next().await;
    }
    let orphans: Vec<u32> = {
        let mut jobs = jobs.lock().unwrap();
        jobs.watched.remove(&client);
        let ids = jobs.live.iter().filter(|(_, (c, _))| *c == client);
        let ids: Vec<u32> = ids.map(|(id, _)| *id).collect();
        for id in &ids {
            jobs.live.remove(id);
        }
        ids
    };
    for id in orphans {
        let _ = conn.object_server().remove::<View, _>(job_path(id)).await;
        sink(SystemEvent::JobEnded {
            id,
            cancelled: true,
            error: None,
        });
    }
}

/// Asks the app to pause, resume or cancel one of its jobs.
pub async fn request(id: u32, op: JobOp) -> zbus::Result<()> {
    let Some(conn) = CONN.get() else {
        return Ok(());
    };
    let emitter = SignalEmitter::new(conn, job_path(id))?;
    match op {
        JobOp::Cancel => View::cancel_requested(&emitter).await,
        JobOp::Suspend => View::suspend_requested(&emitter).await,
        JobOp::Resume => View::resume_requested(&emitter).await,
    }
}

pub async fn serve_jobs(sink: EventSink) {
    let jobs = Shared::default();
    let server = Server {
        jobs: jobs.clone(),
        sink: sink.clone(),
    };
    let builder = zbus::connection::Builder::session()
        .and_then(|b| b.serve_at(PATH, server))
        .and_then(|b| b.serve_at(PATH, KuiServer));
    let conn = match builder {
        Ok(b) => b.build().await,
        Err(err) => Err(err),
    };
    let conn = match conn {
        Ok(conn) => conn,
        Err(err) => return warn!("cannot show file copies: {err}"),
    };
    let Ok(dbus) = DBusProxy::new(&conn).await else {
        return;
    };
    for name in NAMES {
        let name = name.try_into().expect("valid name");
        match dbus
            .request_name(name, RequestNameFlags::DoNotQueue.into())
            .await
        {
            Ok(RequestNameReply::PrimaryOwner) => {}
            // Plasma's applet shows them.
            other => return debug!("file copies are shown by someone else: {other:?}"),
        }
    }
    info!("showing the progress of file copies");
    let _ = CONN.set(conn.clone());
    if let Err(err) = watch_skwir(conn, jobs, sink).await {
        warn!("cannot show skwir's copies: {err}");
    }
}

/// What a launcher entry says: `Some(percent)` while its progress is shown.
fn launcher_percent(props: &HashMap<String, OwnedValue>) -> Option<u8> {
    let visible = props.get("progress-visible")?;
    if !bool::try_from(visible).ok()? {
        return None;
    }
    let progress = props.get("progress").and_then(|v| f64::try_from(v).ok());
    Some((progress.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u8)
}

/// skwir does not use KDE's job views: it only publishes a percentage for the dock, with
/// no file name and no way to pause or cancel.
async fn watch_skwir(conn: Connection, jobs: Shared, sink: EventSink) -> zbus::Result<()> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("com.canonical.Unity.LauncherEntry")?
        .member("Update")?
        .arg(0, SKWIR)?
        .build();
    let mut updates = zbus::MessageStream::for_match_rule(rule, &conn, None).await?;
    while let Some(msg) = updates.next().await {
        let Ok(msg) = msg else { continue };
        let body = msg.body();
        let Ok((_, props)) = body.deserialize::<(String, HashMap<String, OwnedValue>)>() else {
            continue;
        };
        let header = msg.header();
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let mut watch = false;
        let event = {
            let mut jobs = jobs.lock().unwrap();
            let found = jobs.live.iter().find(|(_, (c, _))| *c == sender);
            let old = found.map(|(_, (_, job))| job.clone());
            match (old, launcher_percent(&props)) {
                (None, None) => continue,
                (Some(job), Some(percent)) if job.percent == percent => continue,
                (Some(job), None) => {
                    jobs.live.remove(&job.id);
                    SystemEvent::JobEnded {
                        id: job.id,
                        // ponytail: it never says how it ended; stopping short means
                        // cancelled or failed, and skwir's own window tells which.
                        cancelled: job.percent < 95,
                        error: None,
                    }
                }
                (old, Some(percent)) => {
                    let mut job = old.unwrap_or_else(|| {
                        jobs.last_id += 1;
                        Job {
                            id: jobs.last_id,
                            detail: "skwir".into(),
                            ..Default::default()
                        }
                    });
                    job.percent = percent;
                    jobs.live.insert(job.id, (sender.clone(), job.clone()));
                    watch = jobs.watched.insert(sender.clone());
                    SystemEvent::Job(job)
                }
            }
        };
        sink(event);
        if watch {
            let watch = watch_client(conn.clone(), sender, jobs.clone(), sink.clone());
            tokio::spawn(watch);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn props(list: &[(&str, Value<'_>)]) -> HashMap<String, OwnedValue> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.try_to_owned().unwrap()))
            .collect()
    }

    #[test]
    fn updates_only_count_when_something_shown_changes() {
        let mut job = Job::default();
        let first = props(&[
            ("title", "Copiando".into()),
            ("descriptionValue1", "/home/j/Vídeos/peli.mkv".into()),
            ("destUrl", "file:///mnt/usb".into()),
            ("percent", 12u32.into()),
        ]);
        assert!(merge(&mut job, &first));
        assert_eq!((job.detail.as_str(), job.percent), ("peli.mkv", 12));
        assert_eq!(job.dest.as_deref(), Some("file:///mnt/usb"));
        assert!(!merge(&mut job, &first));
        assert!(!merge(&mut job, &props(&[("speed", 5u64.into())])));
        assert!(merge(&mut job, &props(&[("suspended", true.into())])));
        // Wrong types are ignored, not trusted.
        assert!(!merge(&mut job, &props(&[("percent", "x".into())])));
        assert!(merge(&mut job, &props(&[("percent", 900u32.into())])));
        assert_eq!(job.percent, 100);
    }

    #[test]
    fn launcher_progress_needs_to_be_visible() {
        let shown = |v: bool, p: f64| {
            launcher_percent(&props(&[
                ("progress-visible", v.into()),
                ("progress", p.into()),
            ]))
        };
        assert_eq!(shown(true, 0.53), Some(53));
        assert_eq!(shown(true, 7.0), Some(100));
        assert_eq!(shown(false, 0.53), None);
        assert_eq!(launcher_percent(&props(&[("count", 1i64.into())])), None);
    }
}
