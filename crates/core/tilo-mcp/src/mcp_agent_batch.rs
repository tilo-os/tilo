//! Concurrent batching helpers for `tilo_ls(paths)` and `tilo_read(paths)`.

use super::*;

pub(super) const MAX_BATCH_PATHS: usize = 8;

fn non_empty(value: Option<&str>) -> bool {
    value.is_some_and(|s| !s.trim().is_empty())
}

fn check_batch_paths(paths: &[String]) -> Result<(), Failure> {
    if paths.is_empty() || paths.len() > MAX_BATCH_PATHS {
        return Err(format!("paths must hold 1 to {MAX_BATCH_PATHS} paths").into());
    }
    Ok(())
}

fn finish_batch(
    ok: usize,
    total: usize,
    text: String,
    structured: bool,
    key: &str,
    typed: &[Value],
) -> Reply {
    let mut reply = if ok != 0 {
        Reply::ok(text)
    } else {
        Reply::failed(text)
    };
    // Preserve useful partial results while withholding a final success.
    if ok != total {
        reply.progress = ToolProgress::Incomplete;
    }
    if structured {
        reply.structured = Some(json!({ key: typed }));
    }
    reply
}

enum JoinState<F: std::future::Future> {
    Pending(std::pin::Pin<Box<F>>),
    Done(Option<F::Output>),
}

pub(super) async fn join_all<F: std::future::Future>(futures: Vec<F>) -> Vec<F::Output> {
    let mut states: Vec<JoinState<F>> = futures
        .into_iter()
        .map(|f| JoinState::Pending(Box::pin(f)))
        .collect();
    std::future::poll_fn(|cx| {
        let mut all_done = true;
        for state in &mut states {
            if let JoinState::Pending(fut) = state {
                match fut.as_mut().poll(cx) {
                    std::task::Poll::Ready(out) => *state = JoinState::Done(Some(out)),
                    std::task::Poll::Pending => all_done = false,
                }
            }
        }
        if all_done {
            std::task::Poll::Ready(
                states
                    .iter_mut()
                    .filter_map(|s| match s {
                        JoinState::Done(out) => out.take(),
                        JoinState::Pending(_) => None,
                    })
                    .collect(),
            )
        } else {
            std::task::Poll::Pending
        }
    })
    .await
}

impl<H: ActionProvider + Send + Sync + 'static> McpServer<H> {
    pub(super) async fn agent_ls_batch(
        &self,
        paths: Vec<String>,
        args: LsArgs,
        structured: bool,
    ) -> Result<Reply, Failure> {
        if non_empty(args.path.as_deref()) {
            return Err("pass `path` or `paths`, not both".into());
        }
        if non_empty(args.cursor.as_deref()) {
            return Err("cursor is for a single `path`, not `paths`".into());
        }
        check_batch_paths(&paths)?;
        let (kind, limit) = (args.kind, args.limit);
        let results = join_all(
            paths
                .iter()
                .map(|path| {
                    let kind = kind.clone();
                    Box::pin(async move {
                        let expanded = self.expand_reference(path).await?;
                        self.agent_ls_one(
                            LsArgs {
                                path: Some(expanded),
                                paths: None,
                                kind,
                                limit,
                                cursor: None,
                            },
                            structured,
                        )
                        .await
                    })
                })
                .collect(),
        )
        .await;
        let mut text = String::new();
        let mut typed = Vec::with_capacity(paths.len());
        let total = paths.len();
        let mut ok = 0_usize;
        for (path, res) in paths.into_iter().zip(results) {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            match res {
                Ok(r) if !r.failed => {
                    ok = ok.saturating_add(1);
                    text.push_str(&r.text);
                    if structured {
                        typed.push(
                            r.structured
                                .unwrap_or_else(|| json!({"path": path, "text": r.text})),
                        );
                    }
                }
                Ok(r) => {
                    let _ = write!(text, "{path}\n{}", r.text);
                    if structured {
                        typed.push(json!({"path": path, "error": r.text}));
                    }
                }
                Err(e) => {
                    let _ = write!(text, "{path}\nfailed: {e}");
                    if structured {
                        typed.push(json!({"path": path, "error": e.to_string()}));
                    }
                }
            }
        }
        Ok(finish_batch(
            ok, total, text, structured, "listings", &typed,
        ))
    }

    pub(super) async fn agent_read_batch(
        &self,
        paths: Vec<String>,
        args: ReadArgs,
        structured: bool,
    ) -> Result<Reply, Failure> {
        check_batch_paths(&paths)?;
        if non_empty(args.cursor.as_deref()) {
            return Err("cursor is for a single `path`, not `paths`".into());
        }
        let budget = args.max_chars.unwrap_or(READ_CHARS).clamp(200, 200_000);
        let per_path = budget
            .checked_div(paths.len())
            .unwrap_or(READ_CHARS)
            .max(500);
        let results = join_all(
            paths
                .iter()
                .map(|path| {
                    Box::pin(async move {
                        let expanded = self.expand_reference(path).await?;
                        self.agent_read_one_raw(&expanded, None, Some(per_path), structured)
                            .await
                    })
                })
                .collect(),
        )
        .await;
        let mut text = String::new();
        let mut typed = Vec::with_capacity(paths.len());
        let total = paths.len();
        let mut ok = 0_usize;
        let mut any_outside = false;
        for (path, res) in paths.into_iter().zip(results) {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            match res {
                Ok((r, outside)) => {
                    any_outside |= outside;
                    ok = ok.saturating_add(usize::from(!r.failed));
                    let _ = write!(text, "== {path} ==\n{}", r.text);
                    if structured {
                        typed.push(r.structured.unwrap_or_else(
                            || json!({"path": path, "text": r.text, "failed": r.failed}),
                        ));
                    }
                }
                Err(e) => {
                    let _ = write!(text, "== {path} ==\nfailed: {e}");
                    if structured {
                        typed.push(json!({"path": path, "error": e.to_string()}));
                    }
                }
            }
        }
        let reply = finish_batch(ok, total, text, structured, "reads", &typed);
        Ok(if any_outside { reply.labelled() } else { reply })
    }
}
