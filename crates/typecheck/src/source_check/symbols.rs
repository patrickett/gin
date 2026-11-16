//! Interned names of one check. Every file's identifiers were interned while parsing; each
//! file's spellings join this check's table once, for work proportional to their length. After
//! that, a name read from the source is its symbol in constant work, and the module's
//! declarations are found through symbol-keyed indexes, not by comparing strings.
//!
//! Text that leaves the check (interfaces, case tags, diagnostics) stays text: a [`Sym`] is
//! meaningful only within the check that issued it, and orders nothing that is published.
use std::collections::{HashMap, HashSet};

use super::*;

/// A name of this check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Sym(u32);

/// A declaration found under one name, or several: those are left to the sorted table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Indexed {
    One(usize),
    Several,
}

#[derive(Debug, Default)]
pub(super) struct Interner {
    names: Vec<Box<str>>,
    index: HashMap<Box<str>, Sym>,
    /// By file: the file's own symbols as this check's, in the file's numbering.
    files: Vec<Vec<Sym>>,
    /// The module's types and functions by name; `None` until the tables are final.
    pub(super) types: Option<HashMap<Sym, Indexed>>,
    pub(super) functions: Option<HashMap<Sym, Indexed>>,
    /// Methods by the owner's name and the method's.
    pub(super) methods: Option<HashMap<(Sym, Sym), Indexed>>,
    /// How many top-level items of every file declare each name.
    pub(super) item_names: Option<HashMap<Sym, u32>>,
    /// Every name in the type and function tables, and how far into each table it was read:
    /// the tables only grow, so each entry is interned once.
    declared: HashSet<Sym>,
    absorbed: (usize, usize),
    /// Names read from the source, by the address and length of their text: the tree is
    /// immutable for the check, so each occurrence is interned once.
    by_address: HashMap<(usize, usize), Sym>,
    /// Each layout's name, interned the first time a method of it is looked up.
    layouts: HashMap<usize, Sym>,
}

impl Interner {
    fn insert(&mut self, text: &str) -> Sym {
        if let Some(&symbol) = self.index.get(text) {
            return symbol;
        }
        let symbol = Sym(u32::try_from(self.names.len()).expect("names fit the work budget"));
        self.names.push(text.into());
        self.index.insert(text.into(), symbol);
        symbol
    }

    fn find(&self, text: &str) -> Option<Sym> {
        self.index.get(text).copied()
    }
}

fn index_table(interner: &mut Interner, table: &[(String, usize)]) -> HashMap<Sym, Indexed> {
    let mut index = HashMap::with_capacity(table.len());
    for (name, target) in table {
        let symbol = interner.insert(name);
        index
            .entry(symbol)
            .and_modify(|found| {
                if *found != Indexed::One(*target) {
                    *found = Indexed::Several;
                }
            })
            .or_insert(Indexed::One(*target));
    }
    index
}

impl<'a> Checker<'a> {
    /// Join every file's interned identifiers to this check's table, once.
    pub(super) fn intern_files(&mut self) -> Result<()> {
        let files = self.files;
        for file in files {
            // A file whose text was replaced after parsing is read by its spellings alone.
            let names: &[Box<str>] = if file.symbols.describe(&file.text) {
                file.symbols.names()
            } else {
                &[]
            };
            let mut mapped = Vec::with_capacity(names.len());
            for name in names {
                self.charge(name.len() + 1)?;
                mapped.push(self.symbols.insert(name));
            }
            self.symbols.files.push(mapped);
        }
        Ok(())
    }

    /// `text` as a name of this check: work proportional to its length, to hash it.
    pub(super) fn intern(&mut self, text: &str) -> Result<Sym> {
        self.charge(text.len() + 1)?;
        Ok(self.symbols.insert(text))
    }

    /// `text`, owned by the source tree, as a name of this check: interned the first time this
    /// occurrence is read, constant work after that.
    pub(super) fn source_symbol(&mut self, text: &'a str) -> Result<Sym> {
        self.charge(1)?;
        let key = (text.as_ptr() as usize, text.len());
        if let Some(&symbol) = self.symbols.by_address.get(&key) {
            return Ok(symbol);
        }
        let symbol = self.intern(text)?;
        self.symbols.by_address.insert(key, symbol);
        Ok(symbol)
    }

    /// Whether the identifier token at `span` is spelled `text`, when the parser interned it:
    /// `None` when it did not (a keyword, a literal, or a tree not parsed).
    pub(super) fn spelled_at(&mut self, span: SpanId, text: &'a str) -> Result<Option<bool>> {
        let Some(at) = self.symbol_at(span)? else {
            return Ok(None);
        };
        Ok(Some(self.source_symbol(text)? == at))
    }

    /// Whether the identifier token at `span` is spelled `text`, when both are already known:
    /// the token interned by the parser and `text` an occurrence of the source already read.
    /// Only the source's own strings are in the memo, so text built elsewhere never matches.
    pub(super) fn known_spelling(&mut self, span: SpanId, text: &str) -> Result<Option<bool>> {
        let Some(&symbol) = self
            .symbols
            .by_address
            .get(&(text.as_ptr() as usize, text.len()))
        else {
            return Ok(None);
        };
        let Some(at) = self.symbol_at(span)? else {
            return Ok(None);
        };
        Ok(Some(symbol == at))
    }

    /// The method `method` of the layout `layout`: the layout's name interned once, the method's
    /// read from its span.
    pub(super) fn layout_method(
        &mut self,
        layout: usize,
        method: &'a Name,
    ) -> Result<Option<usize>> {
        if self.symbols.methods.is_some() {
            let owner = match self.symbols.layouts.get(&layout) {
                Some(&owner) => owner,
                None => {
                    let name = self.module.layouts[layout].schema.name.clone();
                    let owner = self.intern(&name)?;
                    self.symbols.layouts.insert(layout, owner);
                    owner
                }
            };
            let method = self.name_symbol(method.span_id, &method.value)?;
            if let Some(found) = self.indexed_pair(owner, method)? {
                return Ok(found);
            }
        }
        let owner = self.module.layouts[layout].schema.name.clone();
        self.lookup_method(&owner, &method.value)
    }

    /// The method `method` of the type or trait named `owner` in the source.
    pub(super) fn named_method(
        &mut self,
        owner: &'a str,
        method: &'a Name,
    ) -> Result<Option<usize>> {
        if self.symbols.methods.is_some() {
            let owner_symbol = self.source_symbol(owner)?;
            let method_symbol = self.name_symbol(method.span_id, &method.value)?;
            if let Some(found) = self.indexed_pair(owner_symbol, method_symbol)? {
                return Ok(found);
            }
        }
        self.lookup_method(owner, &method.value)
    }

    fn indexed_pair(&mut self, owner: Sym, method: Sym) -> Result<Option<Option<usize>>> {
        self.charge(1)?;
        let methods = self
            .symbols
            .methods
            .as_ref()
            .expect("checked by the caller");
        Ok(match methods.get(&(owner, method)) {
            None => Some(None),
            Some(Indexed::One(target)) => Some(Some(*target)),
            Some(Indexed::Several) => None,
        })
    }

    /// The symbol of the identifier at `span`, interned while parsing: constant work. `None`
    /// for a span that is no identifier token (or a tree that was not parsed).
    pub(super) fn symbol_at(&mut self, span: SpanId) -> Result<Option<Sym>> {
        self.charge(1)?;
        let Some(file) = self.symbols.files.get(span.file() as usize) else {
            return Ok(None);
        };
        let Some(local) = self.files[span.file() as usize].symbols.at(span) else {
            return Ok(None);
        };
        Ok(file.get(local.index()).copied())
    }

    /// The symbol of the name `text` written at `span`: by its span when the parser interned
    /// it and the spelling agrees, otherwise by its text.
    pub(super) fn name_symbol(&mut self, span: SpanId, text: &str) -> Result<Sym> {
        if let Some(symbol) = self.symbol_at(span)?
            && self.symbols.names[symbol.0 as usize].len() == text.len()
        {
            return Ok(symbol);
        }
        self.intern(text)
    }

    /// Index the final type and function tables by name, and methods by owner and name.
    pub(super) fn index_symbols(&mut self) -> Result<()> {
        let work = self
            .module
            .type_names
            .iter()
            .chain(&self.module.function_names)
            .map(|(name, _)| name.len() + 2)
            .sum();
        self.charge(work)?;
        let types = index_table(&mut self.symbols, &self.module.type_names);
        let functions = index_table(&mut self.symbols, &self.module.function_names);
        let mut methods = HashMap::new();
        for (name, target) in &self.module.function_names {
            let Some((owner, method)) = name.rsplit_once('.') else {
                continue;
            };
            let key = (self.symbols.insert(owner), self.symbols.insert(method));
            methods
                .entry(key)
                .and_modify(|found| {
                    if *found != Indexed::One(*target) {
                        *found = Indexed::Several;
                    }
                })
                .or_insert(Indexed::One(*target));
        }
        self.symbols.types = Some(types);
        self.symbols.functions = Some(functions);
        self.symbols.methods = Some(methods);
        Ok(())
    }

    /// Read the entries appended to the type and function tables since the last read.
    /// Called before the tables are sorted, which reorders them.
    pub(super) fn absorb_tables(&mut self) -> Result<()> {
        let (types, functions) = self.symbols.absorbed;
        let fresh: Vec<String> = self.module.type_names[types.min(self.module.type_names.len())..]
            .iter()
            .chain(&self.module.function_names[functions.min(self.module.function_names.len())..])
            .map(|(name, _)| name.clone())
            .collect();
        for name in fresh {
            let symbol = self.intern(&name)?;
            self.symbols.declared.insert(symbol);
        }
        self.symbols.absorbed = (
            self.module.type_names.len(),
            self.module.function_names.len(),
        );
        Ok(())
    }

    pub(super) fn reserve_name(&mut self, name: &str) -> Result<()> {
        let symbol = self.intern(name)?;
        self.symbols.declared.insert(symbol);
        Ok(())
    }

    /// Whether `name` is already declared.
    pub(super) fn declared_name(&mut self, name: &str) -> Result<bool> {
        self.absorb_tables()?;
        let symbol = self.intern(name)?;
        Ok(self.symbols.declared.contains(&symbol))
    }

    /// The type or function named by `symbol`: `Some(found)` when the index decides it,
    /// `None` when it is not built or the name is declared more than once.
    pub(super) fn indexed_symbol(
        &mut self,
        symbol: Sym,
        function: bool,
    ) -> Result<Option<Option<usize>>> {
        self.charge(1)?;
        let index = if function {
            &self.symbols.functions
        } else {
            &self.symbols.types
        };
        Ok(index.as_ref().and_then(|index| match index.get(&symbol) {
            None => Some(None),
            Some(Indexed::One(target)) => Some(Some(*target)),
            Some(Indexed::Several) => None,
        }))
    }

    /// The method `owner.method`: `Some(found)` when the index decides it.
    pub(super) fn indexed_method(
        &mut self,
        owner: &str,
        method: &str,
    ) -> Result<Option<Option<usize>>> {
        if self.symbols.methods.is_none() {
            return Ok(None);
        }
        self.charge(owner.len() + method.len() + 2)?;
        let (Some(owner), Some(method)) = (self.symbols.find(owner), self.symbols.find(method))
        else {
            // A name never interned is no method's.
            return Ok(Some(None));
        };
        let methods = self.symbols.methods.as_ref().expect("checked above");
        Ok(match methods.get(&(owner, method)) {
            None => Some(None),
            Some(Indexed::One(target)) => Some(Some(*target)),
            Some(Indexed::Several) => None,
        })
    }

    /// How many top-level items of every file declare `symbol`, counted once for the module.
    pub(super) fn items_named(&mut self, symbol: Sym) -> Result<usize> {
        if self.symbols.item_names.is_none() {
            let files = self.files;
            let mut counts: HashMap<Sym, u32> = HashMap::new();
            for item in files.iter().flat_map(|file| &file.items) {
                let name = match &item.value {
                    Item::Type(declaration) => &declaration.name,
                    Item::Binding(binding) => &binding.name,
                    _ => continue,
                };
                let symbol = self.name_symbol(name.span_id, &name.value)?;
                *counts.entry(symbol).or_default() += 1;
            }
            self.symbols.item_names = Some(counts);
        }
        self.charge(1)?;
        Ok(self
            .symbols
            .item_names
            .as_ref()
            .expect("built above")
            .get(&symbol)
            .copied()
            .unwrap_or(0) as usize)
    }
}
