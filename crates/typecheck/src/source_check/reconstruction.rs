//! Casts between numbers and domains, and who may make a value of a type out of memory.
use super::*;

impl<'a> Checker<'a> {
    pub(super) fn cast_target(&mut self, expression: &'a Expression) -> Result<SourceType> {
        self.charge(self.proof.generics.len())?;
        let scope: Vec<_> = self
            .proof
            .generics
            .iter()
            .enumerate()
            .map(|(index, name)| {
                (
                    *name,
                    SourceType::Generic {
                        index: index as u32,
                    },
                )
            })
            .collect();
        self.resolve_type(expression, &scope)
    }

    /// `value as Target`: a number (or a domain over one) viewed as another domain. The
    /// conversion holds only where the value's range is proved to fit.
    pub(super) fn reconstruct(&mut self, value: Value, target: SourceType) -> Result<Value> {
        self.charge(1)?;
        self.number_cast(value, target)
    }
}
