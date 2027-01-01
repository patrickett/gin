//! What LLVM is told about a function's arrays: each array parameter is a scope of its own, and
//! every read and write through one is tagged as that scope and none of the others.
//!
//! The checker proved what makes this true. An array lent `mut` is reached through nothing else
//! while the call lasts, an array lent `ref` is written by nobody, and two views made from
//! addresses are held together only when they are proved apart. So two parameters never name
//! the same bytes where one of them is written.
//!
//! The checker hands over none of these proofs: the scopes follow from the borrow rules alone.
//! A change to what `ref`, `mut` or a view of an address may alias must change this file too.
//!
//! The scopes are declared at the top of the function, so that when LLVM copies the function
//! into a caller, each copy gets scopes of its own: two copies with their arguments swapped are
//! not taken to be apart from each other. LLVM copies only a scope that is distinct: one named
//! by a string is the same scope in every copy.
//!
//! TODO: only arrays passed as parameters are scopes. An array a record holds and lends (a
//! `mut [Byte; len]` field, or `self.storage` in a method) is reached through the record's
//! registers and is not tagged, so a method that fills one array from another still has LLVM
//! test at run time whether they overlap. Each such field is apart from the other parameters on
//! the same grounds as a parameter is; tagging it means following the address out of the
//! record's registers in `origin`.

use super::*;

#[derive(Default)]
pub(crate) struct Scopes {
    /// The function's name, which describes the scopes.
    function: String,
    /// The function's symbol, qualified by its module, which numbers its distinct scopes.
    symbol: String,
    /// The array parameters, each a scope.
    parameters: Vec<u32>,
    /// For each node, the array parameter its address comes from, if one.
    origin: Vec<Option<u32>>,
}

impl Scopes {
    pub(crate) fn of(
        context: &Context<'_>,
        function: &CheckedSourceFunction,
        body: &CheckedSourceBody,
    ) -> Self {
        let parameters: Vec<u32> = function
            .parameters
            .iter()
            .enumerate()
            .filter(|(_, ty)| {
                matches!(ty, SourceType::Array { .. }) && context.passing_width(ty) == Some(1)
            })
            .map(|(index, _)| index as u32)
            .collect();
        // Telling one scope apart from nothing tells LLVM nothing.
        if parameters.len() < 2 {
            return Self::default();
        }
        let mut origin: Vec<Option<u32>> = Vec::with_capacity(body.expressions.len());
        for expr in &body.expressions {
            let from = match &expr.kind {
                CheckedSourceBodyKind::Parameter { index }
                    if parameters.contains(index)
                        && matches!(expr.ty, SourceType::Array { .. }) =>
                {
                    Some(*index)
                }
                // Part of an array, or a view taken as an array of its length: the same bytes.
                CheckedSourceBodyKind::SubArray { base, .. } => {
                    origin.get(*base as usize).copied().flatten()
                }
                CheckedSourceBodyKind::Widen { operand }
                    if matches!(expr.ty, SourceType::Array { .. }) =>
                {
                    origin.get(*operand as usize).copied().flatten()
                }
                _ => None,
            };
            origin.push(from);
        }
        Self {
            function: function.name.replace(['"', '\\'], "_"),
            symbol: format!("{}.{}", context.module, function.name),
            parameters,
            origin,
        }
    }

    /// A distinct attribute is told apart in the module's text by a number, here a hash of
    /// what it is the scope of.
    fn scope(&self, parameter: u32) -> String {
        format!(
            "#llvm.alias_scope<id = distinct[{}]<>, domain = #llvm.alias_scope_domain<id = distinct[{}]<>, description = \"{2}\">, description = \"{2}.{parameter}\">",
            fnv(&format!("{}.{parameter}", self.symbol)),
            fnv(&self.symbol),
            self.function,
        )
    }

    /// One declaration per scope, for the top of the function.
    pub(crate) fn declarations(&self) -> Vec<String> {
        self.parameters
            .iter()
            .map(|parameter| {
                format!(
                    "    llvm.intr.experimental.noalias.scope.decl {}",
                    self.scope(*parameter)
                )
            })
            .collect()
    }

    /// The attributes for a read or write at an address that node `pointer` gives: its own
    /// scope, apart from the other parameters', when the address is a parameter's. An array may
    /// start at any address, so nothing is said of its alignment but that.
    pub(crate) fn tags(&self, pointer: u32, bits: u32) -> String {
        let anywhere = if bits > 8 { "alignment = 1 : i64" } else { "" };
        let Some(own) = self.origin.get(pointer as usize).copied().flatten() else {
            return match anywhere {
                "" => String::new(),
                _ => format!(" {{{anywhere}}}"),
            };
        };
        let comma = if anywhere.is_empty() { "" } else { ", " };
        let others: Vec<String> = self
            .parameters
            .iter()
            .filter(|other| **other != own)
            .map(|other| self.scope(*other))
            .collect();
        format!(
            " {{alias_scopes = [{}], noalias_scopes = [{}]{comma}{anywhere}}}",
            self.scope(own),
            others.join(", ")
        )
    }
}

/// The 64-bit FNV-1a hash of `text`.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}
