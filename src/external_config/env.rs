use nixos_manager_apply_protocol::config_file::syntax::{self, single_line, valid_name};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub enum Field {
    Name,
    Value,
}

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub value: String,
    original_name: Option<String>,
    indent: String,
    ending: String,
}

#[derive(Clone)]
enum Line {
    Raw(String),
    Entry(Entry),
}

#[derive(Clone)]
pub struct Document {
    lines: Vec<Line>,
    newline: &'static str,
}

impl Document {
    pub fn parse(source: &str) -> Result<Self, usize> {
        let newline = if source
            .split_once('\n')
            .is_some_and(|(first, _)| first.ends_with('\r'))
        {
            "\r\n"
        } else {
            "\n"
        };
        let mut lines = Vec::new();
        // retain each original line ending for lossless edits
        for (index, raw) in source.split_inclusive('\n').enumerate() {
            lines.push(match syntax::parse_line(raw).ok_or(index + 1)? {
                syntax::Line::Verbatim => Line::Raw(raw.into()),
                syntax::Line::Assignment {
                    indent,
                    name,
                    value,
                    ending,
                } => Line::Entry(Entry {
                    name: name.into(),
                    value: value.into(),
                    original_name: Some(name.into()),
                    indent: indent.into(),
                    ending: ending.into(),
                }),
            });
        }
        Ok(Self { lines, newline })
    }

    pub fn entries(&self) -> impl Iterator<Item = (usize, &Entry)> {
        self.lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| match line {
                Line::Entry(entry) => Some((i, entry)),
                Line::Raw(_) => None,
            })
    }

    pub fn next_index(&self) -> usize {
        self.lines.len()
    }

    pub fn edit(&mut self, index: usize, field: Field, text: String) {
        if index == self.lines.len() && !text.is_empty() {
            self.lines.push(Line::Entry(Entry {
                name: String::new(),
                value: String::new(),
                original_name: None,
                indent: String::new(),
                ending: self.newline.into(),
            }));
        }
        if let Some(Line::Entry(entry)) = self.lines.get_mut(index) {
            match field {
                Field::Name => entry.name = text,
                Field::Value => entry.value = text,
            }
            if entry.original_name.is_none() && entry.name.is_empty() && entry.value.is_empty() {
                self.lines.remove(index);
            }
        }
    }

    pub fn remove(&mut self, index: usize) {
        if matches!(self.lines.get(index), Some(Line::Entry(_))) {
            self.lines.remove(index);
        }
    }

    pub fn errors(&self) -> HashMap<usize, &'static str> {
        let mut seen = HashSet::new();
        let duplicates: HashSet<_> = self
            .entries()
            .filter_map(|(_, e)| (!seen.insert(e.name.as_str())).then_some(e.name.as_str()))
            .collect();
        self.entries()
            .filter_map(|(i, e)| {
                let error = if !valid_name(&e.name) {
                    "external-invalid-name"
                } else if !single_line(&e.value) {
                    "external-invalid-value"
                } else if duplicates.contains(e.name.as_str())
                    && e.original_name.as_ref() != Some(&e.name)
                {
                    "external-duplicate"
                } else {
                    return None;
                };
                Some((i, error))
            })
            .collect()
    }

    pub fn render(&self) -> String {
        let mut result = String::new();
        for line in &self.lines {
            match line {
                Line::Raw(raw) => result.push_str(raw),
                Line::Entry(entry) => {
                    if entry.original_name.is_none()
                        && !result.is_empty()
                        && !result.ends_with('\n')
                    {
                        result.push_str(self.newline);
                    }
                    result.push_str(&entry.indent);
                    result.push_str(&entry.name);
                    result.push('=');
                    result.push_str(&entry.value);
                    result.push_str(&entry.ending);
                }
            }
        }
        result
    }
}
