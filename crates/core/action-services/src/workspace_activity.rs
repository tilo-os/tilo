//! Where the workspace's activity is served: the provider its calls name. Its records, its
//! actions and their arguments are declared where the session answers them
//! (`tilo_session_core::desktop::activity::vocabulary`), which names the same provider and the
//! application its window shows (`tilo_app_id::apps::ACTIVITY`).

/// The provider the session serves workspace activity under.
pub const PROVIDER: &str = "tilo.activity";
