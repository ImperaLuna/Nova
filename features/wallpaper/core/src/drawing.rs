use super::*;

#[derive(Default)]
pub(crate) struct Shown {
    pub(crate) outputs: BTreeMap<String, PathBuf>,
    pub(crate) unfollowed: Option<Choice<PathBuf>>,
}

pub(crate) struct Awww {
    pub(crate) shown: Shown,
    pub(crate) restarts: Restarts,
    pub(crate) start_at: Option<Instant>,
    pub(crate) resend: Backoff,
    pub(crate) resend_at: Option<Instant>,
}

pub(crate) fn images(choice: &Choice, outputs: &Outputs, logger: &Logger) -> Choice<PathBuf> {
    let sources: BTreeSet<&Source> = choice.all().collect();
    let readable: BTreeMap<&Source, PathBuf> = sources
        .into_iter()
        .filter_map(|source| match source.image() {
            Ok(path) => Some((source, path)),
            Err(problem) => {
                logger.warn(LOG_SOURCE, &problem.to_string());
                None
            }
        })
        .collect();
    let image = |source: &Source| readable.get(source).cloned();
    let each = |outputs: &BTreeMap<String, Source>| {
        outputs.iter().filter_map(|(name, source)| Some((name.clone(), image(source)?))).collect()
    };
    match outputs {
        Outputs::Unknown => Choice::default(),
        Outputs::Known(names) => Choice { path: None, outputs: each(&choice.per_output(names)) },
        Outputs::Unfollowed => Choice { path: choice.path.as_ref().and_then(image), outputs: each(&choice.outputs) },
    }
}

pub(crate) fn show(wanted: &Choice<PathBuf>, outputs: &Outputs, shown: &mut Shown, drive: Drive) -> bool {
    let Drive { path_var, logger, stopped } = drive;
    match outputs {
        Outputs::Unknown => true,
        Outputs::Known(names) => {
            let mut changes: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
            for (name, path) in wanted.per_output(names) {
                if shown.outputs.get(&name) != Some(&path) {
                    changes.entry(path).or_default().push(name);
                }
            }
            let mut all_shown = true;
            for (path, names) in changes {
                if stopped() {
                    return true;
                }
                match send_image(&path, Some(&names), path_var) {
                    Ok(()) => shown.outputs.extend(names.into_iter().map(|name| (name, path.clone()))),
                    Err(e) => {
                        logger.warn(LOG_SOURCE, &format!("can't show {}: {e}", path.display()));
                        all_shown = false;
                    }
                }
            }
            all_shown
        }
        Outputs::Unfollowed => {
            if shown.unfollowed.as_ref() == Some(wanted) {
                return true;
            }
            let every = wanted.path.iter().map(|path| (path, None));
            let own = wanted.outputs.iter().map(|(name, path)| (path, Some(vec![name.clone()])));
            let mut all_shown = true;
            for (path, names) in every.chain(own) {
                if stopped() {
                    return true;
                }
                if let Err(e) = send_image(path, names.as_deref(), path_var) {
                    logger.warn(LOG_SOURCE, &format!("can't show {}: {e}", path.display()));
                    all_shown = false;
                }
            }
            shown.unfollowed = all_shown.then(|| wanted.clone());
            all_shown
        }
    }
}

pub(crate) fn query(path_var: &str) -> std::io::Result<std::process::Output> {
    let mut query = awww(path_var);
    query.args(["query", "--namespace", NAMESPACE]);
    child::output_within(query, QUERY_TIMEOUT)
}

pub(crate) fn send_image(path: &Path, outputs: Option<&[String]>, path_var: &str) -> Result<(), String> {
    let mut command = awww(path_var);
    command.args([
        "img",
        "--namespace",
        NAMESPACE,
        "--transition-type",
        TRANSITION,
        "--transition-duration",
        TRANSITION_SECONDS,
        "--transition-fps",
        TRANSITION_FPS,
        "--resize",
        RESIZE,
    ]);
    if let Some(outputs) = outputs {
        command.arg("--outputs").arg(outputs.join(","));
    }
    command.arg(path);
    let output = child::output_within(command, IMAGE_TIMEOUT).map_err(|e| e.to_string())?;
    match output.status.success() {
        true => Ok(()),
        false => Err(format!("{CLIENT} {}: {}", output.status, String::from_utf8_lossy(&output.stderr).trim())),
    }
}

pub(crate) fn awww(path_var: &str) -> Command {
    let mut command = Command::new(CLIENT);
    command.env("PATH", path_var);
    command
}
