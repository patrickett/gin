//! The `#unchecked` marker of a function: the trust boundary that `ref`/`mut` do not cross.
//!
//! An address is a number: no loan is recorded for it, so nothing keeps what it names alive or
//! unaliased. Memory is reached through it only by viewing it as an array (`extents.rs`).
use super::*;

/// Whether `expression` is `#unchecked(...)`, which the language no longer has: it is
/// recognised only to say where the marker goes instead.
pub(super) fn is_unchecked(expression: &Expression) -> bool {
    matches!(&expression.value, Expr::Call { callee, .. }
        if matches!(&callee.value, Expr::Query { name, .. } if name.value == "unchecked"))
}

impl<'a> Checker<'a> {
    /// An operation that stops being proved is allowed only in a function marked `#unchecked`.
    pub(super) fn require_acceptance(&mut self, span: SpanId, operation: &str) -> Result<()> {
        self.charge(1)?;
        if self.unchecked {
            return Ok(());
        }
        self.culprit = Some(span);
        let detail =
            format!("{operation} stops being checked; do it in a function marked `#unchecked`");
        Err(self.explain(SourceCheckError::MissingAcceptance, detail))
    }
}

impl<'a> Checker<'a> {
    /// `number as Domain`: the number viewed in the domain, accepted when its range is proved to
    /// fit. Nothing is converted at run time.
    pub(super) fn number_cast(&mut self, value: Value, target: SourceType) -> Result<Value> {
        let number = match self.domain_number(value) {
            Ok(number) if matches!(number.ty, SourceType::Integer { .. }) => number,
            Ok(_) | Err(SourceCheckError::Type) => {
                let detail = format!(
                    "`as` views a number as another number type, but this is {}",
                    self.value_phrase(value)
                );
                return Err(self.explain(SourceCheckError::Type, detail));
            }
            Err(other) => return Err(other),
        };
        self.view_as(number, target)
    }
}
