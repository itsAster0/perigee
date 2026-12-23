//! The rows, by column. No engine types besides plain values.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering as Atomic};

use perigee_types::{ModuleFault, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Number,
    String,
    Boolean,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Number(f64),
    Bool(bool),
    Str(Box<str>),
}

/// A row that isn't in the table yet, by column. Nothing for a field that wasn't given.
pub type Draft = Vec<Option<Cell>>;

enum Column {
    /// NaN stands for a missing value, since no real one is.
    Number(Vec<f64>),
    Bool(Vec<Option<bool>>),
    Str {
        text: Vec<Option<Box<str>>>,
        /// Lowercase, made by the first search or sort that needs it and kept up to date from
        /// then on.
        folded: Option<Vec<Option<Box<str>>>>,
    },
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Number(u64),
    Str(Box<str>),
}

/// What all tables of one context may hold together.
#[derive(Clone)]
pub struct Budget {
    used: Arc<AtomicUsize>,
    max: usize,
}

impl Budget {
    pub fn new(max: usize) -> Self {
        Self {
            used: Arc::default(),
            max,
        }
    }

    fn take(&self, bytes: usize) -> Result<(), ModuleFault> {
        self.used
            .try_update(Atomic::AcqRel, Atomic::Acquire, |used| {
                used.checked_add(bytes).filter(|used| *used <= self.max)
            })
            .map(drop)
            .map_err(|_| ModuleFault::limit("tables use too much memory"))
    }

    fn give_back(&self, bytes: usize) {
        self.used.fetch_sub(bytes, Atomic::AcqRel);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Test {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Test {
    fn holds(self, order: Ordering) -> bool {
        match self {
            Self::Eq => order.is_eq(),
            Self::Ne => order.is_ne(),
            Self::Lt => order.is_lt(),
            Self::Le => order.is_le(),
            Self::Gt => order.is_gt(),
            Self::Ge => order.is_ge(),
        }
    }
}

pub struct Condition {
    pub field: String,
    pub test: Test,
    pub value: Value,
}

#[derive(Default)]
pub struct Filter {
    pub conditions: Vec<Condition>,
    /// The text, and the fields to look in or all of them.
    pub search: Option<(String, Option<Vec<String>>)>,
}

pub struct SortBy {
    pub field: String,
    pub descending: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Totals {
    pub count: usize,
    pub sum: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// What a row costs besides its cells: its place in the index.
const ROW_BYTES: usize = 48;

pub struct Rows {
    names: Vec<String>,
    columns: Vec<Column>,
    key: usize,
    index: HashMap<Key, u32>,
    len: usize,
    bytes: usize,
    budget: Budget,
}

impl Drop for Rows {
    fn drop(&mut self) {
        self.budget.give_back(self.bytes);
    }
}

fn fold(text: &str) -> Box<str> {
    text.to_lowercase().into()
}

fn text_bytes(text: &Option<Box<str>>) -> usize {
    size_of::<Option<Box<str>>>() + text.as_ref().map_or(0, |text| text.len())
}

fn unknown() -> ModuleFault {
    ModuleFault::invalid_argument("the table has no such field")
}

fn wrong() -> ModuleFault {
    ModuleFault::invalid_argument("a value or field has the wrong type")
}

impl Rows {
    pub fn new(
        fields: BTreeMap<String, FieldKind>,
        key: &str,
        budget: Budget,
    ) -> Result<Self, ModuleFault> {
        let names: Vec<_> = fields.keys().cloned().collect();
        let at = names.iter().position(|name| name == key);
        let at = at.ok_or_else(unknown)?;
        if fields[key] == FieldKind::Boolean {
            return Err(ModuleFault::invalid_argument(
                "the key must be a number or a string",
            ));
        }
        let columns = (fields.values())
            .map(|kind| match kind {
                FieldKind::Number => Column::Number(Vec::new()),
                FieldKind::Boolean => Column::Bool(Vec::new()),
                FieldKind::String => Column::Str {
                    text: Vec::new(),
                    folded: None,
                },
            })
            .collect();
        Ok(Self {
            names,
            columns,
            key: at,
            index: HashMap::new(),
            len: 0,
            bytes: 0,
            budget,
        })
    }

    /// An empty table with the same fields. It has lowercase copies where this one has them, so
    /// that whoever fills it makes them too.
    pub fn like(&self) -> Self {
        let columns = (self.columns.iter())
            .map(|column| match column {
                Column::Number(_) => Column::Number(Vec::new()),
                Column::Bool(_) => Column::Bool(Vec::new()),
                Column::Str { folded, .. } => Column::Str {
                    text: Vec::new(),
                    folded: folded.as_ref().map(|_| Vec::new()),
                },
            })
            .collect();
        Self {
            names: self.names.clone(),
            columns,
            key: self.key,
            index: HashMap::new(),
            len: 0,
            bytes: 0,
            budget: self.budget.clone(),
        }
    }

    /// Whether both hold the same rows in the same order. They have the same fields.
    pub fn same(&self, other: &Self) -> bool {
        self.len == other.len
            && (self.columns.iter().zip(&other.columns)).all(|pair| match pair {
                (Column::Number(a), Column::Number(b)) => a
                    .iter()
                    .zip(b)
                    .all(|(a, b)| a == b || a.is_nan() && b.is_nan()),
                (Column::Bool(a), Column::Bool(b)) => a == b,
                (Column::Str { text: a, .. }, Column::Str { text: b, .. }) => a == b,
                _ => false,
            })
    }

    /// Frees everything at once.
    pub fn clear(&mut self) {
        for column in &mut self.columns {
            *column = match column {
                Column::Number(_) => Column::Number(Vec::new()),
                Column::Bool(_) => Column::Bool(Vec::new()),
                Column::Str { .. } => Column::Str {
                    text: Vec::new(),
                    folded: None,
                },
            };
        }
        self.index = HashMap::new();
        self.len = 0;
        self.budget.give_back(std::mem::take(&mut self.bytes));
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn kinds(&self) -> Vec<FieldKind> {
        (self.columns.iter())
            .map(|column| match column {
                Column::Number(_) => FieldKind::Number,
                Column::Bool(_) => FieldKind::Boolean,
                Column::Str { .. } => FieldKind::String,
            })
            .collect()
    }

    fn column(&self, name: &str) -> Result<usize, ModuleFault> {
        // Names come from a sorted map.
        self.names
            .binary_search_by(|known| known.as_str().cmp(name))
            .map_err(|_| unknown())
    }

    /// Reads a row that a script made.
    pub fn draft(&self, fields: BTreeMap<String, Value>) -> Result<Draft, ModuleFault> {
        let mut draft = vec![None; self.names.len()];
        for (name, value) in fields {
            let at = self.column(&name)?;
            let cell = match (value, &self.columns[at]) {
                (Value::Null, _) => Cell::Null,
                (Value::Number(n), Column::Number(_)) if n.is_finite() => Cell::Number(n),
                (Value::Bool(b), Column::Bool(_)) => Cell::Bool(b),
                (Value::Str(text), Column::Str { .. }) => Cell::Str(text.into()),
                _ => return Err(wrong()),
            };
            draft[at] = Some(cell);
        }
        Ok(draft)
    }

    fn key_of(value: &Cell) -> Option<Key> {
        match value {
            // Both zeros are one key.
            Cell::Number(n) => Some(Key::Number((n + 0.0).to_bits())),
            Cell::Str(text) => Some(Key::Str(text.clone())),
            Cell::Null | Cell::Bool(_) => None,
        }
    }

    fn find(&self, key: &Value) -> Option<u32> {
        let cell = match key {
            Value::Number(n) => Cell::Number(*n),
            Value::Str(text) => Cell::Str(text.as_str().into()),
            _ => return None,
        };
        self.index.get(&Self::key_of(&cell)?).copied()
    }

    /// Adds or changes rows, and returns whether that made a difference. Refuses all or none.
    pub fn upsert(&mut self, drafts: Vec<Draft>) -> Result<bool, ModuleFault> {
        let count = drafts.len();
        let mut keys = Vec::with_capacity(count);
        // The most that this can add. What a change replaces is given back below.
        let mut most = 0;
        for draft in &drafts {
            let key = draft[self.key].as_ref().and_then(Self::key_of);
            keys.push(key.ok_or_else(|| ModuleFault::invalid_argument("a row has no key"))?);
            most += ROW_BYTES + self.names.len() * 2 * size_of::<Option<Box<str>>>();
            for (cell, column) in draft.iter().zip(&self.columns) {
                if let Some(Cell::Str(text)) = cell {
                    // Lowercase text is at most half as long again.
                    let folds = matches!(
                        column,
                        Column::Str {
                            folded: Some(_),
                            ..
                        }
                    );
                    most += if folds { 3 * text.len() } else { text.len() };
                }
            }
        }
        if self.len + count > u32::MAX as usize {
            return Err(ModuleFault::limit("the table has too many rows"));
        }
        self.budget.take(most)?;
        let before = self.bytes;
        let mut changed = false;
        for (draft, key) in drafts.into_iter().zip(keys) {
            let known = self.index.get(&key).copied();
            let at = match known {
                Some(at) => at as usize,
                None => {
                    self.index.insert(key, self.len as u32);
                    self.len += 1;
                    self.bytes += ROW_BYTES;
                    changed = true;
                    self.len - 1
                }
            };
            for (column, cell) in self.columns.iter_mut().zip(draft) {
                match (known, cell) {
                    (Some(_), None) => {}
                    (Some(_), Some(cell)) if column.holds(at, &cell) => {}
                    (Some(_), Some(cell)) => {
                        changed = true;
                        let old = column.bytes_at(at);
                        column.put(at, cell);
                        self.bytes = self.bytes + column.bytes_at(at) - old;
                    }
                    (None, cell) => {
                        column.push(cell.unwrap_or(Cell::Null));
                        self.bytes += column.bytes_at(at);
                    }
                }
            }
        }
        // `most` covers whatever was added, so this never gives back too much.
        self.budget.give_back(before + most - self.bytes);
        Ok(changed)
    }

    pub fn remove(&mut self, keys: &[Value]) -> usize {
        let mut gone = vec![false; self.len];
        let mut count = 0;
        for key in keys {
            if let Some(at) = self.find(key)
                && !std::mem::replace(&mut gone[at as usize], true)
            {
                count += 1;
            }
        }
        if count == 0 {
            return 0;
        }
        let mut freed = count * ROW_BYTES;
        for column in &mut self.columns {
            for at in (0..self.len).filter(|at| gone[*at]) {
                freed += column.bytes_at(at);
            }
            column.keep(&gone);
        }
        // Where each row that stays moves to.
        let mut moved = Vec::with_capacity(self.len);
        let mut next = 0;
        for gone in &gone {
            moved.push(next);
            next += u32::from(!gone);
        }
        self.index.retain(|_, at| {
            let old = *at as usize;
            *at = moved[old];
            !gone[old]
        });
        self.len -= count;
        self.bytes -= freed;
        self.budget.give_back(freed);
        count
    }

    fn fold(&mut self, at: usize) -> Result<(), ModuleFault> {
        let Column::Str { text, folded } = &mut self.columns[at] else {
            return Ok(());
        };
        if folded.is_some() {
            return Ok(());
        }
        let made: Vec<_> = (text.iter())
            .map(|text| text.as_deref().map(fold))
            .collect();
        let bytes = made.iter().map(text_bytes).sum();
        self.budget.take(bytes)?;
        self.bytes += bytes;
        *folded = Some(made);
        Ok(())
    }

    fn folded(&self, at: usize) -> &[Option<Box<str>>] {
        match &self.columns[at] {
            Column::Str {
                folded: Some(folded),
                ..
            } => folded,
            _ => &[],
        }
    }

    /// The rows that pass, in the order they were added.
    fn matching(&mut self, filter: &Filter) -> Result<Vec<u32>, ModuleFault> {
        let mut ids: Vec<u32> = (0..self.len as u32).collect();
        for condition in &filter.conditions {
            let at = self.column(&condition.field)?;
            self.columns[at].retain(&mut ids, condition)?;
        }
        if let Some((text, fields)) = &filter.search
            && !text.is_empty()
        {
            let mut columns = Vec::new();
            match fields {
                Some(names) => {
                    for name in names {
                        let at = self.column(name)?;
                        if !matches!(self.columns[at], Column::Str { .. }) {
                            return Err(wrong());
                        }
                        columns.push(at);
                    }
                }
                None => columns.extend(
                    (0..self.columns.len())
                        .filter(|at| matches!(self.columns[*at], Column::Str { .. })),
                ),
            }
            for at in &columns {
                self.fold(*at)?;
            }
            let columns: Vec<_> = columns.iter().map(|at| self.folded(*at)).collect();
            let text = fold(text);
            let finder = memchr::memmem::Finder::new(text.as_bytes());
            ids.retain(|id| {
                columns.iter().any(|column| {
                    (column[*id as usize].as_deref())
                        .is_some_and(|cell| finder.find(cell.as_bytes()).is_some())
                })
            });
        }
        Ok(ids)
    }

    /// How many rows pass, and the page of them.
    pub fn select(
        &mut self,
        filter: &Filter,
        sort: &[SortBy],
        offset: usize,
        limit: usize,
    ) -> Result<(usize, Vec<u32>), ModuleFault> {
        let mut sorts = Vec::with_capacity(sort.len());
        for by in sort {
            let at = self.column(&by.field)?;
            self.fold(at)?;
            sorts.push((at, by.descending));
        }
        let mut ids = self.matching(filter)?;
        let total = ids.len();
        let start = offset.min(total);
        let end = start.saturating_add(limit).min(total);
        if !sorts.is_empty() && start < end {
            // The position settles ties, so equal rows keep their order without a stable sort.
            let order = |a: &u32, b: &u32| {
                (sorts.iter())
                    .map(|(at, descending)| self.columns[*at].order(*a, *b, *descending))
                    .find(|order| order.is_ne())
                    .unwrap_or_else(|| a.cmp(b))
            };
            // Only the page has to be in order.
            if end < total {
                ids.select_nth_unstable_by(end - 1, order);
                ids.truncate(end);
            }
            ids.sort_unstable_by(order);
        }
        ids.truncate(end);
        ids.drain(..start);
        Ok((total, ids))
    }

    pub fn totals(&mut self, field: &str, filter: &Filter) -> Result<Totals, ModuleFault> {
        let at = self.column(field)?;
        let ids = self.matching(filter)?;
        let Column::Number(numbers) = &self.columns[at] else {
            return Err(wrong());
        };
        let mut totals = Totals::default();
        for n in (ids.iter().map(|id| numbers[*id as usize])).filter(|n| !n.is_nan()) {
            totals.count += 1;
            totals.sum += n;
            totals.min = Some(totals.min.map_or(n, |min| min.min(n)));
            totals.max = Some(totals.max.map_or(n, |max| max.max(n)));
        }
        Ok(totals)
    }

    /// Which columns to return. All of them by default.
    pub fn pick(&self, fields: Option<&[String]>) -> Result<Vec<usize>, ModuleFault> {
        match fields {
            None => Ok((0..self.names.len()).collect()),
            Some(fields) => fields.iter().map(|name| self.column(name)).collect(),
        }
    }

    pub fn row(&self, id: u32, columns: &[usize]) -> BTreeMap<String, Value> {
        let value = |at: usize| match &self.columns[at] {
            Column::Number(n) => Some(n[id as usize])
                .filter(|n| !n.is_nan())
                .map(Value::Number),
            Column::Bool(b) => b[id as usize].map(Value::Bool),
            Column::Str { text, .. } => {
                (text[id as usize].as_deref()).map(|text| Value::Str(text.to_owned()))
            }
        };
        (columns.iter())
            .filter_map(|at| Some((self.names[*at].clone(), value(*at)?)))
            .collect()
    }

    pub fn get(&self, key: &Value) -> Option<BTreeMap<String, Value>> {
        let all: Vec<_> = (0..self.names.len()).collect();
        Some(self.row(self.find(key)?, &all))
    }
}

impl Column {
    fn push(&mut self, cell: Cell) {
        match self {
            Self::Number(all) => all.push(f64::NAN),
            Self::Bool(all) => all.push(None),
            Self::Str { text, folded } => {
                text.push(None);
                if let Some(folded) = folded {
                    folded.push(None);
                }
            }
        }
        let last = match self {
            Self::Number(all) => all.len(),
            Self::Bool(all) => all.len(),
            Self::Str { text, .. } => text.len(),
        };
        self.put(last - 1, cell);
    }

    /// The cell has the column's type or is null. Whoever made the draft checked that.
    fn put(&mut self, at: usize, cell: Cell) {
        match (self, cell) {
            (Self::Number(all), Cell::Number(n)) => all[at] = n,
            (Self::Number(all), _) => all[at] = f64::NAN,
            (Self::Bool(all), Cell::Bool(b)) => all[at] = Some(b),
            (Self::Bool(all), _) => all[at] = None,
            (Self::Str { text, folded }, cell) => {
                let new = match cell {
                    Cell::Str(new) => Some(new),
                    _ => None,
                };
                if let Some(folded) = folded {
                    folded[at] = new.as_deref().map(fold);
                }
                text[at] = new;
            }
        }
    }

    fn holds(&self, at: usize, cell: &Cell) -> bool {
        match (self, cell) {
            (Self::Number(all), Cell::Number(n)) => all[at] == *n,
            (Self::Number(all), _) => all[at].is_nan(),
            (Self::Bool(all), Cell::Bool(b)) => all[at] == Some(*b),
            (Self::Bool(all), _) => all[at].is_none(),
            (Self::Str { text, .. }, Cell::Str(new)) => text[at].as_ref() == Some(new),
            (Self::Str { text, .. }, _) => text[at].is_none(),
        }
    }

    fn bytes_at(&self, at: usize) -> usize {
        match self {
            Self::Number(_) => size_of::<f64>(),
            Self::Bool(_) => size_of::<Option<bool>>(),
            Self::Str { text, folded } => {
                text_bytes(&text[at]) + folded.as_ref().map_or(0, |all| text_bytes(&all[at]))
            }
        }
    }

    fn keep(&mut self, gone: &[bool]) {
        fn keep<T>(all: &mut Vec<T>, gone: &[bool]) {
            let mut gone = gone.iter();
            all.retain(|_| !gone.next().copied().unwrap_or(false));
            all.shrink_to_fit();
        }
        match self {
            Self::Number(all) => keep(all, gone),
            Self::Bool(all) => keep(all, gone),
            Self::Str { text, folded } => {
                keep(text, gone);
                if let Some(folded) = folded {
                    keep(folded, gone);
                }
            }
        }
    }

    fn retain(&self, ids: &mut Vec<u32>, condition: &Condition) -> Result<(), ModuleFault> {
        let test = condition.test;
        // Nothing is before or after a missing value.
        let missing = |is_missing: bool| match test {
            Test::Eq => is_missing,
            Test::Ne => !is_missing,
            _ => false,
        };
        let absent = test == Test::Ne;
        match (self, &condition.value) {
            (Self::Number(all), Value::Null) => {
                ids.retain(|id| missing(all[*id as usize].is_nan()));
            }
            (Self::Bool(all), Value::Null) => {
                ids.retain(|id| missing(all[*id as usize].is_none()));
            }
            (Self::Str { text, .. }, Value::Null) => {
                ids.retain(|id| missing(text[*id as usize].is_none()));
            }
            (Self::Number(all), Value::Number(value)) => ids.retain(|id| {
                (all[*id as usize].partial_cmp(value)).map_or(absent, |order| test.holds(order))
            }),
            (Self::Bool(all), Value::Bool(value)) => ids
                .retain(|id| all[*id as usize].map_or(absent, |cell| test.holds(cell.cmp(value)))),
            (Self::Str { text, .. }, Value::Str(value)) => ids.retain(|id| {
                (text[*id as usize].as_deref())
                    .map_or(absent, |cell| test.holds(cell.cmp(value.as_str())))
            }),
            _ => return Err(wrong()),
        }
        Ok(())
    }

    /// Missing values come last either way.
    fn order(&self, a: u32, b: u32, descending: bool) -> Ordering {
        fn order<T>(
            a: Option<T>,
            b: Option<T>,
            descending: bool,
            order: impl Fn(&T, &T) -> Ordering,
        ) -> Ordering {
            match (a, b) {
                (Some(a), Some(b)) if descending => order(&b, &a),
                (Some(a), Some(b)) => order(&a, &b),
                (a, b) => a.is_none().cmp(&b.is_none()),
            }
        }
        let (a, b) = (a as usize, b as usize);
        match self {
            Self::Number(all) => {
                let known = |n: f64| Some(n).filter(|n| !n.is_nan());
                order(known(all[a]), known(all[b]), descending, f64::total_cmp)
            }
            Self::Bool(all) => order(all[a], all[b], descending, bool::cmp),
            Self::Str { text, folded } => {
                let all = folded.as_ref().unwrap_or(text);
                order(all[a].as_deref(), all[b].as_deref(), descending, |a, b| {
                    a.cmp(b)
                })
            }
        }
    }
}
