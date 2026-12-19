use laravel::db;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateIntent {
    pub binding_id: String,
    pub request_id: String,
    pub operation: Operation,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchEditSpec {
    #[serde(alias = "file_path", alias = "filePath")]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<String>,
    #[serde(alias = "old_string", alias = "oldString")]
    pub old_text: String,
    #[serde(alias = "new_string", alias = "newString")]
    pub new_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "expectedReplacements")]
    pub expected_replacements: Option<u32>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    StartProcess {
        recipe: super::process::ProcessRecipe,
        cwd: String,
        runtime_ms: u32,
        output_limit_bytes: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        executable: Option<super::process::ExecutableSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shell_command: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        verify: Option<super::process::VerifySpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git_ops: Option<super::process::GitOpsSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        patch_verify: Option<super::process::PatchVerifySpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        service_inspect: Option<super::process::ServiceInspectSpec>,
    },
    ListDirectory {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth: Option<u8>,
    },
    CreateDirectory {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recursive: Option<bool>,
    },
    Move {
        path: String,
        destination: String,
    },
    ReadFile {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u32>,
    },
    ReadMultipleFiles {
        paths: Vec<String>,
    },
    GetFileInfo {
        path: String,
    },
    GetRepoBrief {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_depth: Option<u8>,
    },
    GetCodeOutline {
        path: String,
    },
    ReadSymbol {
        path: String,
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_doc: Option<bool>,
    },
    SearchFiles {
        paths: Vec<String>,
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ignore_case: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_pattern: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_results: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<u32>,
    },
    WriteFile {
        path: String,
        expected_revision: Option<String>,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
    },
    EditFile {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        old_text: String,
        new_text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_replacements: Option<u32>,
    },
    ApplyBatchEdits {
        edits: Vec<BatchEditSpec>,
    },
}
impl Operation {
    pub fn is_mutation(&self) -> bool {
        matches!(
            self,
            Self::WriteFile { .. }
                | Self::EditFile { .. }
                | Self::ApplyBatchEdits { .. }
                | Self::CreateDirectory { .. }
                | Self::Move { .. }
        )
    }
    pub fn is_process(&self) -> bool {
        matches!(self, Self::StartProcess { .. })
    }
    pub fn is_read(&self) -> bool {
        matches!(
            self,
            Self::ReadFile { .. }
                | Self::ReadMultipleFiles { .. }
                | Self::GetFileInfo { .. }
                | Self::GetRepoBrief { .. }
                | Self::GetCodeOutline { .. }
                | Self::ReadSymbol { .. }
                | Self::SearchFiles { .. }
                | Self::ListDirectory { .. }
        )
    }
    pub fn normalize(&mut self) {
        fn clean_rel(path: &str, allow_dot: bool) -> String {
            if path.starts_with('/') {
                return path.to_string();
            }
            let mut s = path;
            while let Some(rest) = s.strip_prefix("./") {
                s = rest;
            }
            if s.len() > 1 {
                s = s.trim_end_matches('/');
            }
            if s.is_empty() && path.starts_with("./") && allow_dot {
                return ".".to_string();
            }
            s.to_string()
        }
        match self {
            Self::StartProcess {
                cwd,
                git_ops,
                patch_verify,
                ..
            } => {
                *cwd = clean_rel(cwd, true);
                if let Some(ops) = git_ops
                    && let Some(path) = ops.path.as_mut()
                {
                    *path = clean_rel(path, true);
                }
                if let Some(pv) = patch_verify {
                    for edit in &mut pv.edits {
                        edit.path = clean_rel(&edit.path, false);
                    }
                }
            }
            Self::ListDirectory { path, .. } | Self::GetFileInfo { path } | Self::GetRepoBrief { path, .. } => {
                *path = clean_rel(path, true);
            }
            Self::CreateDirectory { path, .. }
            | Self::ReadFile { path, .. }
            | Self::GetCodeOutline { path }
            | Self::ReadSymbol { path, .. }
            | Self::WriteFile { path, .. }
            | Self::EditFile { path, .. } => {
                *path = clean_rel(path, false);
            }
            Self::Move { path, destination } => {
                *path = clean_rel(path, false);
                *destination = clean_rel(destination, false);
            }
            Self::ReadMultipleFiles { paths } => {
                for p in paths {
                    *p = clean_rel(p, false);
                }
            }
            Self::SearchFiles { paths, .. } => {
                for p in paths {
                    *p = clean_rel(p, true);
                }
            }
            Self::ApplyBatchEdits { edits } => {
                for edit in edits {
                    edit.path = clean_rel(&edit.path, false);
                }
            }
        }
    }
    pub fn validate(&self) -> laravel::Result<()> {
        let valid = |p: &str| {
            !p.is_empty()
                && p.len() <= 4096
                && !p.chars().any(char::is_control)
                && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
        };
        let revision = |r: &str| r.len() == 64 && r.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'));
        let directory_path =
            |p: &str| valid(p) && p.split('/').all(|c| c.len() <= 255 && !c.starts_with(".roxi-edit-"));
        let ensure = |cond: bool, code: &'static str| -> laravel::Result<()> {
            if cond {
                Ok(())
            } else {
                Err(laravel::abort_with(422, code))
            }
        };
        match self {
            Self::StartProcess {
                recipe,
                cwd,
                runtime_ms,
                output_limit_bytes,
                executable,
                shell_command,
                verify,
                git_ops,
                patch_verify,
                service_inspect,
            } => {
                if *recipe == super::process::ProcessRecipe::WorkspaceExecutableV1 {
                    return ensure(
                        shell_command.is_none()
                            && verify.is_none()
                            && git_ops.is_none()
                            && patch_verify.is_none()
                            && service_inspect.is_none()
                            && cwd == "."
                            && (1000..=30000).contains(runtime_ms)
                            && runtime_ms % 1000 == 0
                            && (1..=super::process::EXECUTABLE_OUTPUT_BYTES).contains(output_limit_bytes)
                            && executable.as_ref().is_some_and(super::process::ExecutableSpec::valid),
                        "invalid_process_parameters",
                    );
                }
                if *recipe == super::process::ProcessRecipe::OwnerShellV1 {
                    return ensure(
                        executable.is_none()
                            && verify.is_none()
                            && git_ops.is_none()
                            && patch_verify.is_none()
                            && service_inspect.is_none()
                            && (cwd == "." || directory_path(cwd))
                            && (100..=super::process::OWNER_SHELL_MAX_RUNTIME_MS).contains(runtime_ms)
                            && (1..=super::process::OWNER_SHELL_MAX_OUTPUT_BYTES).contains(output_limit_bytes)
                            && shell_command
                                .as_deref()
                                .is_some_and(super::process::valid_shell_command),
                        "invalid_process_parameters",
                    );
                }
                if *recipe == super::process::ProcessRecipe::VerifyV1 {
                    return ensure(
                        executable.is_none()
                            && shell_command.is_none()
                            && git_ops.is_none()
                            && patch_verify.is_none()
                            && service_inspect.is_none()
                            && (cwd == "." || directory_path(cwd))
                            && (100..=super::process::TOOL_PROCESS_MAX_RUNTIME_MS).contains(runtime_ms)
                            && (1..=super::process::MAX_OUTPUT_BYTES).contains(output_limit_bytes)
                            && verify.as_ref().is_some_and(super::process::VerifySpec::valid),
                        "invalid_process_parameters",
                    );
                }
                if *recipe == super::process::ProcessRecipe::GitOpsV1 {
                    return ensure(
                        executable.is_none()
                            && shell_command.is_none()
                            && verify.is_none()
                            && patch_verify.is_none()
                            && service_inspect.is_none()
                            && (cwd == "." || directory_path(cwd))
                            && (100..=super::process::TOOL_PROCESS_MAX_RUNTIME_MS).contains(runtime_ms)
                            && (1..=super::process::MAX_OUTPUT_BYTES).contains(output_limit_bytes)
                            && git_ops.as_ref().is_some_and(super::process::GitOpsSpec::valid),
                        "invalid_process_parameters",
                    );
                }
                if *recipe == super::process::ProcessRecipe::PatchVerifyV1 {
                    return ensure(
                        executable.is_none()
                            && shell_command.is_none()
                            && verify.is_none()
                            && git_ops.is_none()
                            && service_inspect.is_none()
                            && (cwd == "." || directory_path(cwd))
                            && (100..=super::process::TOOL_PROCESS_MAX_RUNTIME_MS).contains(runtime_ms)
                            && (1..=super::process::MAX_OUTPUT_BYTES).contains(output_limit_bytes)
                            && patch_verify
                                .as_ref()
                                .is_some_and(super::process::PatchVerifySpec::valid),
                        "invalid_process_parameters",
                    );
                }
                if *recipe == super::process::ProcessRecipe::ServiceInspectV1 {
                    return ensure(
                        executable.is_none()
                            && shell_command.is_none()
                            && verify.is_none()
                            && git_ops.is_none()
                            && patch_verify.is_none()
                            && cwd == "."
                            && (100..=super::process::TOOL_PROCESS_MAX_RUNTIME_MS).contains(runtime_ms)
                            && (1..=super::process::MAX_OUTPUT_BYTES).contains(output_limit_bytes)
                            && service_inspect
                                .as_ref()
                                .is_some_and(super::process::ServiceInspectSpec::valid),
                        "invalid_process_parameters",
                    );
                }
                ensure(
                    executable.is_none()
                        && shell_command.is_none()
                        && verify.is_none()
                        && git_ops.is_none()
                        && patch_verify.is_none()
                        && service_inspect.is_none(),
                    "invalid_process_parameters",
                )?;
                super::process::validate_request(cwd, *runtime_ms, *output_limit_bytes)
                    .map_err(|_| laravel::abort_with(422, "invalid_process_parameters"))?;
                ensure(
                    *recipe != super::process::ProcessRecipe::WorkspaceManifestCheckV1
                        || *output_limit_bytes >= super::process::MANIFEST_REPORT_BYTES as u32,
                    "invalid_process_parameters",
                )
            }
            Self::ListDirectory { path, depth } => {
                ensure(path == "." || directory_path(path), "invalid_path")?;
                ensure(depth.is_none_or(|d| (1..=4).contains(&d)), "invalid_read_parameters")
            }
            Self::CreateDirectory { path, recursive: _ } => ensure(directory_path(path), "invalid_path"),
            Self::Move { path, destination } => ensure(
                directory_path(path)
                    && directory_path(destination)
                    && path != destination
                    && !destination
                        .strip_prefix(path)
                        .is_some_and(|suffix| suffix.starts_with('/')),
                "invalid_path",
            ),
            Self::WriteFile {
                path,
                expected_revision,
                content,
                mode,
            } => {
                ensure(valid(path), "invalid_path")?;
                ensure(expected_revision.as_deref().is_none_or(revision), "invalid_revision")?;
                ensure(
                    content.len() <= 65536 && mode.as_deref().is_none_or(|m| matches!(m, "rewrite" | "append")),
                    "invalid_edit_parameters",
                )
            }
            Self::EditFile {
                path,
                expected_revision,
                old_text,
                new_text,
                expected_replacements,
            } => {
                ensure(valid(path), "invalid_path")?;
                ensure(expected_revision.as_deref().is_none_or(revision), "invalid_revision")?;
                ensure(
                    !old_text.is_empty()
                        && old_text != new_text
                        && old_text.len() <= 65536
                        && new_text.len() <= 65536
                        && expected_replacements.is_none_or(|n| (1..=100).contains(&n)),
                    "invalid_edit_parameters",
                )
            }
            Self::ApplyBatchEdits { edits } => {
                ensure(!edits.is_empty() && edits.len() <= 16, "invalid_edit_parameters")?;
                for e in edits {
                    ensure(valid(&e.path), "invalid_path")?;
                    ensure(e.expected_revision.as_deref().is_none_or(revision), "invalid_revision")?;
                    ensure(
                        !e.old_text.is_empty()
                            && e.old_text != e.new_text
                            && e.old_text.len() <= 65536
                            && e.new_text.len() <= 65536
                            && e.expected_replacements.is_none_or(|n| (1..=100).contains(&n)),
                        "invalid_edit_parameters",
                    )?;
                }
                Ok(())
            }
            Self::ReadFile { path, offset, length } => {
                ensure(valid(path), "invalid_path")?;
                ensure(
                    offset.is_none_or(|v| (-100_000..=1_000_000).contains(&v))
                        && length.is_none_or(|v| (1..=10_000).contains(&v)),
                    "invalid_read_parameters",
                )
            }
            Self::ReadMultipleFiles { paths } => {
                ensure(!paths.is_empty() && paths.len() <= 16, "invalid_read_parameters")?;
                for p in paths {
                    ensure(valid(p), "invalid_path")?;
                }
                Ok(())
            }
            Self::GetFileInfo { path } => ensure(path == "." || directory_path(path), "invalid_path"),
            Self::GetRepoBrief { path, max_depth } => {
                ensure(path == "." || directory_path(path), "invalid_path")?;
                ensure(
                    max_depth.is_none_or(|d| (1..=3).contains(&d)),
                    "invalid_read_parameters",
                )
            }
            Self::GetCodeOutline { path } => ensure(valid(path), "invalid_path"),
            Self::ReadSymbol {
                path,
                symbol,
                include_doc: _,
            } => {
                ensure(valid(path), "invalid_path")?;
                ensure(
                    !symbol.is_empty() && symbol.len() <= 160 && !symbol.chars().any(char::is_control),
                    "invalid_read_parameters",
                )
            }
            Self::SearchFiles {
                paths,
                query,
                search_type,
                ignore_case: _,
                file_pattern,
                max_results,
                offset,
            } => {
                ensure(!paths.is_empty() && paths.len() <= 32, "invalid_path")?;
                for p in paths {
                    ensure(p == "." || valid(p), "invalid_path")?;
                }
                ensure(
                    !query.is_empty()
                        && query.len() <= 256
                        && !query.chars().any(char::is_control)
                        && search_type.as_deref().is_none_or(|t| matches!(t, "content" | "files"))
                        && file_pattern.as_deref().is_none_or(|pat| {
                            !pat.is_empty() && pat.len() <= 256 && !pat.chars().any(char::is_control)
                        })
                        && max_results.is_none_or(|n| (1..=200).contains(&n))
                        && offset.is_none_or(|n| n <= 10_000),
                    "invalid_search_query",
                )
            }
        }
    }
}
#[derive(Debug, Serialize, db::FromRow)]
pub struct Intent {
    pub id: String,
    pub state: String,
    pub binding_id: String,
    pub request_id: String,
    pub operation_digest: String,
    pub project_target: Option<serde_json::Value>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ReadIntentInput {
    #[validate(required, max_length(36))]
    pub binding_id: String,
    #[validate(required, max_length(36))]
    pub request_id: String,
    #[validate(required, max_length(4096))]
    pub path: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct RoutedReadIntentInput {
    #[validate(required, max_length(80))]
    pub machine: String,
    #[validate(max_length(480))]
    pub workspace: Option<String>,
    #[validate(required, max_length(36))]
    pub request_id: String,
    #[validate(required, max_length(4096))]
    pub path: String,
}
