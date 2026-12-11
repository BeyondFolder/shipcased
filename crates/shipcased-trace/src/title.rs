//! Which test a trace recorded: its file, line, `describe` names and name.
//!
//! The trace's title is one string, `invoices.spec.ts:3 › describe › name`, and a name can
//! itself contain ` › `. The trace also embeds the test file (`src/<sha1 of its path>.ts`),
//! so the title is read from that file with assertrust's parser (`assertrust-ir`): the test
//! that starts on the title's line gives its `describe` names and name exactly. The source
//! is used only when its names joined give the title's: a name written as a template
//! literal (`` `pays ${plan}` ``) or built in a loop is kept as the run named it.

use serde::Serialize;

use crate::steps::capitalize;

/// The test a trace recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestTitle {
    /// The test file, relative to Playwright's `testDir`.
    pub file: Option<String>,
    pub line: Option<u32>,
    /// Enclosing `describe` names, outermost first.
    pub suites: Vec<String>,
    pub name: String,
    /// Where the name came from: `"source"` (the embedded test file, read with
    /// assertrust-ir) or `"title"` (the trace's title string, split at ` › `).
    pub from: &'static str,
}

/// Reads the raw trace title. `stack_files` are the absolute paths in the trace's call
/// stacks; `sources` are the `src/…` entries; `read` loads an entry.
pub(crate) fn resolve(
    raw: &str,
    stack_files: &[String],
    sources: &[String],
    mut read: impl FnMut(&str) -> Option<String>,
) -> TestTitle {
    let mut parts = raw.split(" › ");
    let location = parts.next().unwrap_or_default();
    let rest: Vec<String> = parts.map(str::to_owned).collect();
    let (file, line) = match location.rsplit_once(':') {
        Some((file, line)) if line.parse::<u32>().is_ok() => {
            (Some(file.to_owned()), line.parse().ok())
        }
        _ => (None, None),
    };

    if let (Some(file), Some(line)) = (&file, line)
        && let Some(found) = from_source(file, line, stack_files, sources, &mut read)
        && found
            .suites
            .iter()
            .chain([&found.name])
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" › ")
            == rest.join(" › ")
    {
        return found;
    }

    let (name, suites) = match rest.split_last() {
        Some((name, suites)) => (name.clone(), suites.to_vec()),
        None => (raw.to_owned(), Vec::new()),
    };
    TestTitle {
        file,
        line,
        suites,
        name,
        from: "title",
    }
}

fn from_source(
    file: &str,
    line: u32,
    stack_files: &[String],
    sources: &[String],
    read: &mut impl FnMut(&str) -> Option<String>,
) -> Option<TestTitle> {
    let path = stack_files
        .iter()
        .find(|path| path.replace('\\', "/").ends_with(&format!("/{file}")))?;
    let digest = sha1_smol::Sha1::from(path.as_bytes()).hexdigest();
    let entry = sources.iter().find(|name| {
        name.strip_prefix("src/")
            .is_some_and(|n| n.starts_with(&digest))
    })?;
    let source = read(entry)?;
    let ir = assertrust_ir::parse_file(path, &source).ok()?;
    let test = ir.tests.iter().find(|test| test.line == line)?;
    Some(TestTitle {
        file: Some(file.to_owned()),
        line: Some(line),
        suites: test.suites.clone(),
        name: test.name.clone(),
        from: "source",
    })
}

/// `create an invoice` → `Create an invoice`, with its `describe` names in front.
pub fn heading(test: Option<&TestTitle>, fallback: &str) -> String {
    let Some(test) = test else {
        return capitalize(fallback);
    };
    let mut parts: Vec<String> = test.suites.iter().map(|s| capitalize(s)).collect();
    parts.push(capitalize(&test.name));
    parts.join(" › ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_source_wins_over_splitting_the_title() {
        let path = "/repo/tests/a.spec.ts".to_owned();
        let digest = sha1_smol::Sha1::from(path.as_bytes()).hexdigest();
        let source =
            "test.describe('Billing', () => {\n  test('pay › later', async () => {});\n});\n";
        let title = resolve(
            "a.spec.ts:2 › Billing › pay › later",
            &[path],
            &[format!("src/{digest}.ts")],
            |_| Some(source.to_owned()),
        );
        assert_eq!(title.suites, ["Billing"]);
        assert_eq!(title.name, "pay › later");
        assert_eq!(title.from, "source");
    }

    #[test]
    fn a_template_literal_name_keeps_the_title_the_run_gave() {
        let path = "/repo/tests/a.spec.ts".to_owned();
        let digest = sha1_smol::Sha1::from(path.as_bytes()).hexdigest();
        let source =
            "for (const plan of ['monthly']) {\n  test(`pays ${plan}`, async () => {});\n}\n";
        let title = resolve(
            "a.spec.ts:2 › pays monthly",
            &[path],
            &[format!("src/{digest}.ts")],
            |_| Some(source.to_owned()),
        );
        assert_eq!(title.name, "pays monthly");
        assert_eq!(title.from, "title");
    }

    #[test]
    fn without_the_source_the_title_is_split() {
        let title = resolve("a.spec.ts:2 › Billing › pays", &[], &[], |_| None);
        assert_eq!(title.file.as_deref(), Some("a.spec.ts"));
        assert_eq!(title.line, Some(2));
        assert_eq!(title.suites, ["Billing"]);
        assert_eq!(title.name, "pays");
        assert_eq!(title.from, "title");
    }
}
