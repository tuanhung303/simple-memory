//! The `put` command.

use clap::ArgMatches;

use crate::cli::CliOut;
use crate::cli::args::{comma_arg, str_arg, str_list_arg};
use crate::core::injection::instruction_warning;
use crate::core::refs::RefsArg;
use crate::error::SmError;
use crate::service::put::{PutArgs, run_put};

const STDIN_HINT: &str =
    "sm put does not read stdin: give the text as an argument, as in sm put --tag <tag> \"<text>\"";

pub fn run(m: &ArgMatches, out: &mut CliOut) -> Result<i32, SmError> {
    let body_args = str_list_arg(m, "body");
    let body_text = body_args.join(" ");
    let body = body_text.trim();
    if body == "-" {
        return Err(SmError::value(format!(
            "the body is \"-\", but {STDIN_HINT}"
        )));
    }
    if body_args.is_empty() {
        out.eprint(STDIN_HINT)?;
    }
    let refs = comma_arg(m, "refs");
    let tags = comma_arg(m, "tags");
    let supersedes = comma_arg(m, "supersedes");
    let (item_id, _) = run_put(
        body,
        &PutArgs {
            tag: str_arg(m, "tag"),
            kind: str_arg(m, "kind"),
            title: str_arg(m, "title"),
            evidence: str_arg(m, "evidence"),
            refs: &refs,
            tags: &tags,
            source: str_arg(m, "source"),
            repo: str_arg(m, "repo"),
            as_of: str_arg(m, "as_of"),
            supersedes: RefsArg::Str(&supersedes),
            home: None,
            cwd: None,
        },
    )?;
    out.print(&item_id)?;
    let text = format!("{}\n{body}", str_arg(m, "title"));
    if let Some(w) = instruction_warning(&item_id, &text) {
        out.eprint(&w)?;
    }
    Ok(0)
}
