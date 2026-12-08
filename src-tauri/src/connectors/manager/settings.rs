//! Permission changes of a connector. Letting it run tools without asking
//! ("Allow without asking", stored or for this session, or a new connector
//! saved while new connectors start in that mode) needs the core's native
//! confirmation first, which the renderer cannot fake. An edit that moves a
//! connector that runs without asking to another host puts it back to
//! "Always ask". Every permission change, and the mode new connectors start
//! with, is written to the tools audit log (`settings`, with the
//! connector's name and host only) before it is applied: when the entry
//! cannot be written, nothing changes.

use std::future::Future;
use std::path::{Path, PathBuf};

use crate::tools::audit::{self, AuditEntry};

use super::super::model::{ConnectorDef, ConnectorPrefs, ConnectorsFile};
use super::super::permissions::host_of;
use super::{Change, Manager, PermissionMode, SIGNED_OUT, Snapshot, State, find_def, mode_of};

/// Audit `action` of a connector permission change.
pub const AUDIT_ACTION: &str = "connector_mode";
/// The user said no to the native confirmation.
pub const DECLINED: &str = "declined";
/// The connector's mode changed while the confirmation was open.
pub(super) const CHANGED: &str = "The connector changed in the meantime. Try again.";

/// The native confirmation a change needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    pub connector: String,
    /// Only until the app quits.
    pub session: bool,
}

impl Confirmation {
    /// (title, text, accept). Spanish like every core dialog.
    pub fn dialog(&self) -> (&'static str, String, &'static str) {
        let until = if self.session {
            " hasta que cierres la aplicación"
        } else {
            ""
        };
        (
            if self.session {
                "Conector sin preguntar en esta sesión"
            } else {
                "Conector sin preguntar"
            },
            format!(
                "El asistente usará las herramientas del conector {} sin pedirte permiso{until}, \
                 salvo las que el servidor marque como destructivas.\n\n\
                 Los resultados de los conectores pueden contener texto pensado para engañar al \
                 asistente. Después de leer páginas web o resultados de otro conector, seguirá \
                 preguntando antes de usar este conector, y después de leer cualquier resultado \
                 de un conector, antes de hacer órdenes, cambiar archivos o actuar en el \
                 navegador.",
                self.connector
            ),
            if self.session {
                "Permitir en esta sesión"
            } else {
                "Permitir sin preguntar"
            },
        )
    }
}

/// A permission change about to be applied.
struct ModeChange {
    /// `connector "<name>" (<host>)` or `new connectors`.
    subject: String,
    /// The new mode, as audited.
    detail: &'static str,
    confirmation: Option<Confirmation>,
    audit_dir: PathBuf,
}

/// How a connector is named in the audit log: name and URL host only.
fn subject(def: &ConnectorDef) -> String {
    format!("connector \"{}\" ({})", def.name, host_of(&def.url))
}

fn mode_label(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Ask => "ask",
        PermissionMode::Allow => "allow",
    }
}

/// Append the audit entry of a permission change.
fn audit_mode(dir: &Path, subject: &str, detail: &str) -> Result<(), String> {
    audit_mode_outcome(dir, subject, detail, "ok")
}

/// Append the audit entry of a permission change with its `outcome`.
fn audit_mode_outcome(
    dir: &Path,
    subject: &str,
    detail: &str,
    outcome: &str,
) -> Result<(), String> {
    audit::append(
        dir,
        &AuditEntry {
            ts: audit::timestamp_now_rfc3339(),
            event: "settings".into(),
            action: AUDIT_ACTION.into(),
            outcome: outcome.into(),
            grant_id: None,
            profile_id: None,
            detail: Some(format!("{subject}: {detail}")),
        },
    )
}

/// The permission change `change` makes in `state`, if it is one. Without
/// a realm, or for a connector that is not there, it is an error and
/// nothing is applied.
fn mode_change(state: &State, change: &Change) -> Result<Option<ModeChange>, String> {
    let audit_dir = || {
        state
            .realm
            .as_ref()
            .map(|realm| realm.dir.clone())
            .ok_or(SIGNED_OUT)
    };
    let (id, mode) = match change {
        Change::SetMode { id, mode } => (id, Some(*mode)),
        Change::AllowForSession { id } => (id, None),
        Change::SetDefaultMode { mode } => {
            return Ok(Some(ModeChange {
                subject: "new connectors".into(),
                detail: mode_label(*mode),
                confirmation: None,
                audit_dir: audit_dir()?,
            }));
        }
        _ => return Ok(None),
    };
    let audit_dir = audit_dir()?;
    let def = find_def(&state.file, id)?;
    let current = mode_of(&state.file, id);
    let confirm = |session: bool| Confirmation {
        connector: def.name.clone(),
        session,
    };
    let (detail, confirmation) = match mode {
        Some(PermissionMode::Ask) => ("ask", None),
        Some(PermissionMode::Allow) => (
            "allow",
            (current != PermissionMode::Allow).then(|| confirm(false)),
        ),
        None => {
            let allowed = current == PermissionMode::Allow || state.session_allow.contains(id);
            ("allow for this session", (!allowed).then(|| confirm(true)))
        }
    };
    Ok(Some(ModeChange {
        subject: subject(&def),
        detail,
        confirmation,
        audit_dir,
    }))
}

/// The permission side of saving `def`.
pub(super) struct SavedMode {
    /// The audit detail, when the save sets or resets the mode.
    pub detail: Option<&'static str>,
    /// The session allow ends.
    pub end_session: bool,
    pub enabled: bool,
}

/// Set the permission of `def`, about to be saved in `file`. A new
/// connector starts in the default mode, but in Allow only when the user
/// confirmed it (`allow_new`), else in Ask. An edit that moves a connector
/// running without asking (stored or for the session) to another host puts
/// it back to Ask.
pub(super) fn saved_mode(
    file: &mut ConnectorsFile,
    current: Option<&ConnectorDef>,
    def: &ConnectorDef,
    allow_new: bool,
    session_allowed: bool,
) -> SavedMode {
    let start = match file.default_mode {
        PermissionMode::Allow if allow_new => PermissionMode::Allow,
        _ => PermissionMode::Ask,
    };
    let prefs = file
        .prefs
        .entry(def.id.clone())
        .or_insert_with(|| ConnectorPrefs {
            enabled: true,
            permission_mode: start,
            ..ConnectorPrefs::default()
        });
    let allowed = prefs.permission_mode == PermissionMode::Allow;
    let (detail, end_session) = match current {
        None => (allowed.then_some("allow (new connector)"), false),
        Some(current)
            if host_of(&current.url) != host_of(&def.url) && (allowed || session_allowed) =>
        {
            prefs.permission_mode = PermissionMode::Ask;
            (Some("ask (its address moved to another host)"), true)
        }
        Some(_) => (None, false),
    };
    SavedMode {
        detail,
        end_session,
        enabled: prefs.enabled,
    }
}

/// Audit what saving `def` did to its mode (see [`saved_mode`]).
pub(super) fn audit_saved(dir: &Path, def: &ConnectorDef, mode: &SavedMode) -> Result<(), String> {
    match mode.detail {
        Some(detail) => audit_mode(dir, &subject(def), detail),
        None => Ok(()),
    }
}

/// Audit that the save [`audit_saved`] recorded was not stored.
pub(super) fn audit_save_failed(dir: &Path, def: &ConnectorDef, mode: &SavedMode) {
    if let Some(detail) = mode.detail {
        let _ = audit_mode_outcome(dir, &subject(def), detail, "error");
    }
}

impl Manager {
    /// Apply a change from the section, after `confirm` said yes when the
    /// change lets a connector run without asking. A no is an error with
    /// [`DECLINED`] and changes nothing. The decision is taken on the synced
    /// state and checked again under the `writing` lock; the audit entry is
    /// written before the change is applied.
    pub async fn change_confirmed<F, Fut>(
        &self,
        change: Change,
        confirm: F,
    ) -> Result<Snapshot, String>
    where
        F: FnOnce(Confirmation) -> Fut,
        Fut: Future<Output = bool>,
    {
        self.sync().await;
        let first = {
            let state = self.inner.state.lock().await;
            mode_change(&state, &change)?
        };
        let confirmed = match first {
            Some(ModeChange {
                subject,
                confirmation: Some(confirmation),
                ..
            }) => {
                if !confirm(confirmation).await {
                    return Err(DECLINED.into());
                }
                Some(subject)
            }
            _ => None,
        };
        let probe = change.clone();
        self.change_checked(change, move |state| {
            let Some(now) = mode_change(state, &probe)? else {
                return Ok(());
            };
            let same = confirmed.as_deref() == Some(now.subject.as_str());
            if now.confirmation.is_some() && !same {
                return Err(CHANGED.into());
            }
            audit_mode(&now.audit_dir, &now.subject, now.detail)
        })
        .await
    }
}
