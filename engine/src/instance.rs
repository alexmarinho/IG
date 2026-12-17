//! MaScLib instance model and parser (ILOG `MASC 1.0` CSV).
//!
//! A file is a set of sections. Each section declares its columns in a
//! `SECTION|NAMES,COL,...` header row and then lists `SECTION,value,...` data
//! rows, so a value is looked up by column name and columns may come in any
//! order. The sections read here are `MODEL`, `RESOURCE`, `ACTIVITY`,
//! `SETUP_MATRIX`, `DUE_DATE` and `MODE`; every other row is ignored.
//!
//! **Units.** Time fields are integers, kept as written. Money fields are kept
//! in *deci-units* (the written value × 10): the benchmark carries tardiness
//! weights with one decimal place, and the objective has to be exact integer
//! arithmetic. Every cost inside the engine is therefore ten times the
//! published scale, and is divided by ten only when it is printed.
//!
//! **Strictness.** The parser refuses a file it cannot honour exactly rather
//! than guess: more than one machine, more than one mode or due date per
//! activity, a number it cannot read, a time that is not an integer, a cost
//! finer than one decimal place, or a file with no jobs at all are all errors.
//! A column that is simply absent takes its default, which is how the files
//! without setups omit `SETUP_STATE`.

use std::collections::HashMap;
use std::path::Path;

/// Setup matrices are dense (`n_states²` cells each), so a file naming an
/// absurd state index is refused instead of being allowed to exhaust memory.
/// The largest matrix in the shipped instance sets has 11 states.
const MAX_STATES: usize = 1024;

/// `END_MAX` when the file gives none: late enough to never bind, small enough
/// that adding processing and setup times to it cannot overflow.
const NO_DEADLINE: i64 = i64::MAX / 4;

/// One job (a MaScLib *activity*).
///
/// Everywhere else in the engine a job is named by its **index** in
/// [`Instance::jobs`] (jobs are sorted by `id`), not by `id` itself.
#[derive(Debug, Clone)]
pub struct Job {
    /// `ACTIVITY_ID`, as written in the file.
    pub id: usize,
    /// Setup family (`SETUP_STATE`); 0 when the instance has no setups.
    pub fam: usize,
    /// `PROCESSING_TIME`.
    pub p: i64,
    /// Release date (`START_MIN`).
    pub rel: i64,
    /// `DUE_TIME`.
    pub due: i64,
    /// Tardiness penalty per time unit (`TARDINESS_VARIABLE_COST`), deci-units.
    pub w: i64,
    /// `EARLINESS_VARIABLE_COST`, deci-units. Read so the model is complete,
    /// and deliberately **not part of the objective**: the published
    /// best-knowns are tardiness-only (`RESULTS.md` records the check).
    pub e: i64,
    /// `MODE_COST`, deci-units.
    pub mode_cost: i64,
    /// Rejection cost (`UNPERFORMED_COST`), deci-units.
    pub rej: i64,
    /// Hard completion deadline (`END_MAX`).
    pub end_max: i64,
}

#[derive(Debug, Clone)]
pub struct Instance {
    pub name: String,
    pub jobs: Vec<Job>,
    /// Number of setup states; job families and the initial state all index
    /// below it.
    pub n_states: usize,
    /// Setup state the machine starts in.
    pub init_state: usize,
    /// Setup times, flattened `[from * n_states + to]`.
    pub(crate) setup_t: Vec<i64>,
    /// Setup costs in deci-units, flattened `[from * n_states + to]`.
    pub(crate) setup_c: Vec<i64>,
}

impl Instance {
    /// Setup time when a job of family `to` follows the state `from`.
    #[inline(always)]
    pub fn setup_t(&self, from: usize, to: usize) -> i64 {
        self.setup_t[from * self.n_states + to]
    }

    /// Setup cost (deci-units) when a job of family `to` follows the state `from`.
    #[inline(always)]
    pub fn setup_c(&self, from: usize, to: usize) -> i64 {
        self.setup_c[from * self.n_states + to]
    }

    /// Number of jobs.
    pub fn n(&self) -> usize {
        self.jobs.len()
    }

    /// Parse a MaScLib CSV file. An instance whose `MODEL` section gives no
    /// name takes the file's stem.
    pub fn parse(path: &Path) -> Result<Instance, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut inst = Self::parse_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if inst.name.is_empty() {
            if let Some(stem) = path.file_stem() {
                inst.name = stem.to_string_lossy().into_owned();
            }
        }
        Ok(inst)
    }

    /// Parse MaScLib CSV text. See the module documentation for the format,
    /// the units and what is refused.
    pub fn parse_str(text: &str) -> Result<Instance, String> {
        let mut name = String::new();
        let mut headers: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut machines = 0usize;
        let mut init_state = 0usize;
        // activity id -> the fields each section contributes
        let mut fams: HashMap<usize, usize> = HashMap::new();
        let mut dues: HashMap<usize, DueRow> = HashMap::new();
        let mut modes: HashMap<usize, ModeRow> = HashMap::new();
        let mut setups: Vec<SetupRow> = Vec::new();

        // A byte-order mark is what a spreadsheet leaves at the top of a CSV.
        for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut cells = line.split(',').map(str::trim);
            let tag = cells.next().unwrap_or_default();
            if let Some((section, kind)) = tag.split_once('|') {
                // `|NAMES` declares the columns; `|TYPES` and `|KEYS` are not needed.
                if kind == "NAMES" {
                    headers.insert(section, cells.collect());
                }
                continue;
            }
            let row = Row {
                section: tag,
                line: index + 1,
                columns: headers.get(tag).map_or(&[][..], Vec::as_slice),
                cells: cells.collect(),
            };
            match tag {
                "MODEL" => {
                    if let Some(v) = row.cell("NAME") {
                        name = v.to_string();
                    }
                }
                "RESOURCE" => {
                    machines += 1;
                    if machines > 1 {
                        return Err("multi-resource (multi-machine) instances are not supported yet; \
                                    this parser would silently collapse them to a wrong single-machine \
                                    instance"
                            .into());
                    }
                    if row.int("CAPACITY")?.is_some_and(|c| c != 1) {
                        return Err(row.refuse("a machine with CAPACITY other than 1 is not supported"));
                    }
                    init_state = row.index("INITIAL_SETUP_STATE")?.unwrap_or(0);
                }
                "ACTIVITY" => {
                    let id = row.require_index("ACTIVITY_ID")?;
                    let fam = row.index("SETUP_STATE")?.unwrap_or(0);
                    if fams.insert(id, fam).is_some() {
                        return Err(row.refuse("a second ACTIVITY row for the same activity"));
                    }
                }
                "SETUP_MATRIX" => setups.push(SetupRow {
                    from: row.require_index("FROM_STATE")?,
                    to: row.require_index("TO_STATE")?,
                    time: row.duration("SETUP_TIME")?,
                    cost: row.deci("SETUP_COST")?.unwrap_or(0),
                }),
                "DUE_DATE" => {
                    let id = row.require_index("ACTIVITY_ID")?;
                    let due = DueRow {
                        due: row.int("DUE_TIME")?.unwrap_or(0),
                        w: row.deci("TARDINESS_VARIABLE_COST")?.unwrap_or(0),
                        e: row.deci("EARLINESS_VARIABLE_COST")?.unwrap_or(0),
                    };
                    if dues.insert(id, due).is_some() {
                        return Err(row.refuse(
                            "several DUE_DATE rows for one activity are not supported; \
                             the last row would silently win",
                        ));
                    }
                }
                "MODE" => {
                    let id = row.require_index("ACTIVITY_ID")?;
                    let mode = ModeRow {
                        mode_cost: row.deci("MODE_COST")?.unwrap_or(0),
                        p: row.duration("PROCESSING_TIME")?,
                        rel: row.int("START_MIN")?.unwrap_or(0),
                        end_max: row.int("END_MAX")?.unwrap_or(NO_DEADLINE),
                        rej: row.deci("UNPERFORMED_COST")?.unwrap_or(0),
                    };
                    if modes.insert(id, mode).is_some() {
                        return Err("multiple MODE rows for one activity (machine-choice instances) \
                                    are not supported yet; the last row would silently win"
                            .into());
                    }
                }
                _ => {}
            }
        }

        if modes.is_empty() {
            return Err("no MODE rows: this is not a MaScLib instance, or it has no jobs".into());
        }

        let mut ids: Vec<usize> = modes.keys().copied().collect();
        ids.sort_unstable();
        let jobs: Vec<Job> = ids
            .iter()
            .map(|id| {
                let mode = &modes[id];
                // an activity with no due date is never late: due at its deadline, weight 0
                let due = dues.get(id).copied().unwrap_or(DueRow { due: mode.end_max, w: 0, e: 0 });
                Job {
                    id: *id,
                    fam: fams.get(id).copied().unwrap_or(0),
                    p: mode.p,
                    rel: mode.rel,
                    due: due.due,
                    w: due.w,
                    e: due.e,
                    mode_cost: mode.mode_cost,
                    rej: mode.rej,
                    end_max: mode.end_max,
                }
            })
            .collect();

        // Every state anything refers to gets a row and a column, so a family
        // the matrix never mentions still indexes inside it (at zero setup).
        let n_states = 1 + setups
            .iter()
            .map(|s| s.from.max(s.to))
            .chain(jobs.iter().map(|j| j.fam))
            .chain([init_state])
            .max()
            .unwrap_or(0);
        if n_states > MAX_STATES {
            return Err(format!(
                "setup state {} is out of range (at most {MAX_STATES} states are supported)",
                n_states - 1
            ));
        }
        let mut setup_t = vec![0i64; n_states * n_states];
        let mut setup_c = vec![0i64; n_states * n_states];
        for s in setups {
            setup_t[s.from * n_states + s.to] = s.time;
            setup_c[s.from * n_states + s.to] = s.cost;
        }

        Ok(Instance { name, jobs, n_states, init_state, setup_t, setup_c })
    }
}

#[derive(Clone, Copy)]
struct DueRow {
    due: i64,
    w: i64,
    e: i64,
}

struct ModeRow {
    mode_cost: i64,
    p: i64,
    rel: i64,
    end_max: i64,
    rej: i64,
}

struct SetupRow {
    from: usize,
    to: usize,
    time: i64,
    cost: i64,
}

/// One data row, with typed access to its cells by column name.
struct Row<'t, 'h> {
    section: &'t str,
    /// 1-based line number, for error messages
    line: usize,
    columns: &'h [&'t str],
    cells: Vec<&'t str>,
}

impl<'t> Row<'t, '_> {
    /// The cell under `column`; `None` when the section has no such column,
    /// the row is shorter than its header, or the cell is empty. The first
    /// column of that name wins.
    fn cell(&self, column: &str) -> Option<&'t str> {
        let at = self.columns.iter().position(|c| *c == column)?;
        self.cells.get(at).copied().filter(|v| !v.is_empty())
    }

    fn refuse(&self, why: &str) -> String {
        format!("line {}: {} row: {why}", self.line, self.section)
    }

    fn bad(&self, column: &str, value: &str, expected: &str) -> String {
        format!("line {}: {}.{column} is {value:?}, expected {expected}", self.line, self.section)
    }

    /// An integer field (a time). `7` and `7.0` are 7; `7.5` is an error.
    fn int(&self, column: &str) -> Result<Option<i64>, String> {
        match self.cell(column) {
            None => Ok(None),
            Some(v) => fixed_point(v, 0).map(Some).ok_or_else(|| self.bad(column, v, "an integer")),
        }
    }

    /// A processing or setup time: an integer that cannot be negative.
    fn duration(&self, column: &str) -> Result<i64, String> {
        match self.int(column)?.unwrap_or(0) {
            t if t < 0 => Err(self.bad(column, &t.to_string(), "a non-negative time")),
            t => Ok(t),
        }
    }

    /// An activity id or a setup state: a non-negative integer.
    fn index(&self, column: &str) -> Result<Option<usize>, String> {
        match self.int(column)? {
            None => Ok(None),
            Some(v) => {
                usize::try_from(v).map(Some).map_err(|_| self.bad(column, &v.to_string(), "a non-negative integer"))
            }
        }
    }

    fn require_index(&self, column: &str) -> Result<usize, String> {
        self.index(column)?.ok_or_else(|| self.refuse(&format!("no {column}")))
    }

    /// A money field, in deci-units: `0.8` is 8, `150` is 1500, and `0.25` is
    /// an error because it cannot be represented.
    fn deci(&self, column: &str) -> Result<Option<i64>, String> {
        match self.cell(column) {
            None => Ok(None),
            Some(v) => fixed_point(v, 1)
                .map(Some)
                .ok_or_else(|| self.bad(column, v, "a number with at most one decimal place")),
        }
    }
}

/// Read a plain decimal (`-12`, `7.5`, `0.80`) as the integer `value × 10^scale`,
/// exactly: no float is involved, so the same text means the same number in
/// every implementation. `None` when the text is not a plain decimal, when it
/// has more than `scale` significant decimal places, or on overflow.
fn fixed_point(text: &str, scale: usize) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > scale {
        return None;
    }
    let mut value: i64 = 0;
    for digit in whole.bytes().chain(fraction.bytes()) {
        value = value.checked_mul(10)?.checked_add(i64::from(digit - b'0'))?;
    }
    for _ in fraction.len()..scale {
        value = value.checked_mul(10)?;
    }
    Some(if negative { -value } else { value })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A complete two-job instance with a setup matrix, written the way the
    /// benchmark files are.
    const SMALL: &str = "\
ILOG_CSV_FORMAT,6.0
MODEL|NAMES,NAME,START_MIN
MODEL,small,0
RESOURCE|NAMES,RESOURCE_ID,SETUP_MATRIX_ID,INITIAL_SETUP_STATE,CAPACITY,START_MIN
RESOURCE,0,0,1,1,0
ACTIVITY|NAMES,ACTIVITY_ID,SETUP_STATE,PERFORMED_STATUS
ACTIVITY,0,0,PerformedOrUnperformed
ACTIVITY,1,1,PerformedOrUnperformed
SETUP_MATRIX|NAMES,SETUP_MATRIX_ID,FROM_STATE,TO_STATE,SETUP_TIME,SETUP_COST
SETUP_MATRIX,0,0,1,4,2.5
SETUP_MATRIX,0,1,0,3,1
DUE_DATE|NAMES,ACTIVITY_ID,DUE_TIME,TYPE,EARLINESS_VARIABLE_COST,TARDINESS_VARIABLE_COST
DUE_DATE,0,20,Linear,0.2,0.8
DUE_DATE,1,30,Linear,1,2
MODE|NAMES,ACTIVITY_ID,MODE_ID,RESOURCE_ID,MODE_COST,PROCESSING_TIME,START_MIN,END_MAX,UNPERFORMED_COST
MODE,0,0,0,10,5,0,100,150
MODE,1,0,0,0,7,3,90,80.5
";

    /// Replace the first occurrence of `from` in the reference file.
    fn small_with(from: &str, to: &str) -> String {
        assert!(SMALL.contains(from), "fixture has no {from:?}");
        SMALL.replacen(from, to, 1)
    }

    fn error_of(text: &str) -> String {
        Instance::parse_str(text).expect_err("the file should be refused")
    }

    #[test]
    fn reads_every_field_in_its_unit() {
        let inst = Instance::parse_str(SMALL).expect("parses");
        assert_eq!(inst.name, "small");
        assert_eq!(inst.n(), 2);
        assert_eq!((inst.n_states, inst.init_state), (2, 1));
        // times are raw, money is deci
        assert_eq!((inst.setup_t(0, 1), inst.setup_c(0, 1)), (4, 25));
        assert_eq!((inst.setup_t(1, 0), inst.setup_c(1, 0)), (3, 10));
        assert_eq!((inst.setup_t(0, 0), inst.setup_c(1, 1)), (0, 0));
        let a = &inst.jobs[0];
        assert_eq!((a.id, a.fam, a.p, a.rel, a.due, a.end_max), (0, 0, 5, 0, 20, 100));
        assert_eq!((a.w, a.e, a.mode_cost, a.rej), (8, 2, 100, 1500));
        let b = &inst.jobs[1];
        assert_eq!((b.id, b.fam, b.p, b.rel, b.due, b.end_max), (1, 1, 7, 3, 30, 90));
        assert_eq!((b.w, b.e, b.mode_cost, b.rej), (20, 10, 0, 805));
    }

    #[test]
    fn columns_are_found_by_name_not_by_position() {
        let reordered = small_with(
            "MODE|NAMES,ACTIVITY_ID,MODE_ID,RESOURCE_ID,MODE_COST,PROCESSING_TIME,START_MIN,END_MAX,UNPERFORMED_COST\n\
             MODE,0,0,0,10,5,0,100,150\n\
             MODE,1,0,0,0,7,3,90,80.5\n",
            "MODE|NAMES,UNPERFORMED_COST,END_MAX,START_MIN,PROCESSING_TIME,MODE_COST,ACTIVITY_ID\n\
             MODE,150,100,0,5,10,0\n\
             MODE,80.5,90,3,7,0,1\n",
        );
        let a = Instance::parse_str(SMALL).unwrap();
        let b = Instance::parse_str(&reordered).unwrap();
        for (x, y) in a.jobs.iter().zip(&b.jobs) {
            assert_eq!(format!("{x:?}"), format!("{y:?}"));
        }
    }

    /// A missing column, a short row and an empty cell all mean "not given".
    #[test]
    fn absent_values_take_their_defaults() {
        let text = "\
MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME,UNPERFORMED_COST,END_MAX
MODE,0,5,,
MODE,1,6
";
        let inst = Instance::parse_str(text).expect("parses");
        assert_eq!((inst.n_states, inst.init_state), (1, 0));
        for job in &inst.jobs {
            assert_eq!((job.fam, job.rel, job.mode_cost, job.rej, job.w), (0, 0, 0, 0, 0));
            // no deadline, and no due date: never late
            assert_eq!(job.end_max, NO_DEADLINE);
            assert_eq!(job.due, job.end_max);
        }
        assert_eq!(inst.name, "");
    }

    #[test]
    fn jobs_are_ordered_by_activity_id() {
        let text = "\
MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME
MODE,7,1
MODE,2,2
MODE,5,3
";
        let inst = Instance::parse_str(text).unwrap();
        let seen: Vec<(usize, i64)> = inst.jobs.iter().map(|j| (j.id, j.p)).collect();
        assert_eq!(seen, [(2, 2), (5, 3), (7, 1)]);
    }

    #[test]
    fn tolerates_a_byte_order_mark_blank_lines_and_padding() {
        let text = "\u{feff}MODE|NAMES, ACTIVITY_ID , PROCESSING_TIME\r\n\r\n  MODE, 0 , 5 \r\n";
        let inst = Instance::parse_str(text).unwrap();
        assert_eq!((inst.n(), inst.jobs[0].p), (1, 5));
    }

    /// A family that the setup matrix never mentions must still index inside
    /// it; it used to run off the end of the matrix at the first evaluation.
    #[test]
    fn a_family_outside_the_setup_matrix_gets_zero_setups() {
        let text = "\
ACTIVITY|NAMES,ACTIVITY_ID,SETUP_STATE
ACTIVITY,0,3
MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME,UNPERFORMED_COST
MODE,0,5,100
";
        let inst = Instance::parse_str(text).unwrap();
        assert_eq!(inst.n_states, 4);
        assert_eq!((inst.setup_t(0, 3), inst.setup_c(3, 3)), (0, 0));
        let s = crate::State::all_rejected(&inst);
        assert_eq!(s.try_insert(&inst, 0, 0), Some(0));
    }

    #[test]
    fn unreadable_numbers_are_errors_not_zeros() {
        for (from, to, expect) in [
            ("MODE,0,0,0,10,5,", "MODE,0,0,0,10,five,", "MODE.PROCESSING_TIME is \"five\""),
            ("MODE,0,0,0,10,5,", "MODE,0,0,0,10,5.5,", "expected an integer"),
            ("MODE,0,0,0,10,5,", "MODE,0,0,0,10,-5,", "a non-negative time"),
            ("MODE,0,0,0,10,5,", "MODE,0,0,0,1e1,5,", "MODE.MODE_COST is \"1e1\""),
            ("DUE_DATE,0,20,Linear,0.2,0.8", "DUE_DATE,0,20,Linear,0.2,0.85", "at most one decimal place"),
            ("DUE_DATE,0,20,Linear,0.2,0.8", "DUE_DATE,0,20,Linear,0.2,nan", "TARDINESS_VARIABLE_COST"),
            ("SETUP_MATRIX,0,0,1,4,2.5", "SETUP_MATRIX,0,0,-1,4,2.5", "a non-negative integer"),
            ("SETUP_MATRIX,0,0,1,4,2.5", "SETUP_MATRIX,0,,1,4,2.5", "no FROM_STATE"),
            ("ACTIVITY,1,1,", "ACTIVITY,x,1,", "ACTIVITY.ACTIVITY_ID is \"x\""),
        ] {
            let err = error_of(&small_with(from, to));
            assert!(err.contains(expect), "{to:?} gave {err:?}");
        }
        // and the message says where
        let err = error_of(&small_with("MODE,1,0,0,0,7,", "MODE,1,0,0,0,7x,"));
        assert!(err.starts_with("line 17: "), "{err}");
    }

    #[test]
    fn what_cannot_be_honoured_is_refused() {
        for (text, expect) in [
            (small_with("RESOURCE,0,0,1,1,0", "RESOURCE,0,0,1,2,0"), "CAPACITY other than 1"),
            (small_with("RESOURCE,0,0,1,1,0\n", "RESOURCE,0,0,1,1,0\nRESOURCE,1,0,1,1,0\n"), "multi-resource"),
            (small_with("MODE,1,0,0,0,7,3,90,80.5", "MODE,0,1,0,0,7,3,90,80.5"), "multiple MODE rows"),
            (small_with("DUE_DATE,1,30", "DUE_DATE,0,30"), "several DUE_DATE rows"),
            (small_with("ACTIVITY,1,1", "ACTIVITY,0,1"), "second ACTIVITY row"),
            (small_with("SETUP_MATRIX,0,1,0,3,1", "SETUP_MATRIX,0,5000,0,3,1"), "out of range"),
            ("<!doctype html><title>404</title>".to_string(), "no MODE rows"),
            (String::new(), "no MODE rows"),
        ] {
            let err = error_of(&text);
            assert!(err.contains(expect), "expected {expect:?}, got {err:?}");
        }
    }

    #[test]
    fn fixed_point_is_exact() {
        for (text, scale, expect) in [
            ("0", 0, Some(0)),
            ("42", 0, Some(42)),
            ("-7", 0, Some(-7)),
            ("+7", 0, Some(7)),
            ("7.0", 0, Some(7)),
            ("7.", 0, Some(7)),
            ("7.5", 0, None),
            ("0.8", 1, Some(8)),
            ("0.80", 1, Some(8)),
            (".5", 1, Some(5)),
            ("150", 1, Some(1500)),
            ("-2.5", 1, Some(-25)),
            ("0.25", 1, None),
            ("0.45", 1, None),
            ("1e3", 1, None),
            ("inf", 1, None),
            ("NaN", 1, None),
            ("", 1, None),
            (".", 1, None),
            ("-", 1, None),
            ("1,5", 1, None),
            ("12 3", 0, None),
            ("9223372036854775807", 0, Some(i64::MAX)),
            ("9223372036854775808", 0, None),
            ("922337203685477580.7", 1, Some(i64::MAX)),
            ("922337203685477580.8", 1, None),
        ] {
            assert_eq!(fixed_point(text, scale), expect, "{text:?} at scale {scale}");
        }
    }

    #[test]
    fn a_file_without_a_model_name_takes_the_file_stem() {
        let dir = std::env::temp_dir().join(format!("ig-core-instance-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("NAMELESS_07.csv");
        std::fs::write(&path, "MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME\nMODE,0,5\n").unwrap();
        let inst = Instance::parse(&path).unwrap();
        assert_eq!(inst.name, "NAMELESS_07");

        std::fs::write(&path, "MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME\nMODE,0,oops\n").unwrap();
        let err = Instance::parse(&path).unwrap_err();
        assert!(err.contains("NAMELESS_07.csv") && err.contains("line 2"), "{err}");

        let missing = Instance::parse(&dir.join("absent.csv")).unwrap_err();
        assert!(missing.contains("absent.csv"), "{missing}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
