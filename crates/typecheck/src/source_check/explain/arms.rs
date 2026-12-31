//! The arms of a `when`: missing, repeated, or for cases there are none of.
use super::*;

impl<'a> Checker<'a> {
    pub(in crate::source_check) fn arm_again(
        &mut self,
        case: SourceType,
        pattern: &'a Spanned<MatchPattern>,
    ) -> Flaw {
        let detail = format!(
            "{} already has an arm that takes this",
            self.type_phrase(case)
        );
        let fix = "remove one of the two arms".to_owned();
        self.explain(
            SourceCheckError::Duplicate,
            SourceCheckCode::DuplicateArm,
            detail,
            Support::Fix(fix),
        )
        .at(pattern.span_id)
    }

    /// The first number of `lower` to `upper` that none of the `sorted` arms takes.
    pub(in crate::source_check) fn number_without_arm(
        &mut self,
        sorted: &[I256],
        lower: I256,
        upper: I256,
    ) -> Flaw {
        let mut missing = lower;
        for number in sorted {
            if *number == missing {
                missing = missing.checked_add(I256::ONE).unwrap_or(upper);
            }
        }
        let explanation = Explanation {
            numbers: Numbers::Unrelated,
            ..Explanation::new(
                SourceCheckCode::MissingArm,
                format!("the number is in {lower} to {upper}, and no arm takes {missing}"),
                Support::Fix(format!("add an arm for {missing}: `{missing} then ...`")),
            )
        };
        self.explain_with(SourceCheckError::Type, explanation)
    }

    pub(in crate::source_check) fn cases_without_arm(&self, missing: &[SourceType]) -> Flaw {
        if missing.is_empty() {
            return self.miswritten(
                SourceCheckError::Type,
                SourceCheckCode::MissingArm,
                "some value of this has no arm",
                "write one arm for each case, or end with an `else`",
            );
        }
        let labels = missing
            .iter()
            .map(|case| format!("`{}`", self.type_label(*case)));
        let labels: Vec<String> = labels.collect();
        let arms: Option<Vec<String>> = missing.iter().map(|case| self.arm_for(*case)).collect();
        let arms = arms.filter(|arms| {
            let mut distinct = arms.clone();
            distinct.sort_unstable();
            distinct.dedup();
            distinct.len() == arms.len() && arms.len() <= SUGGESTIONS_MAX
        });
        let fix = match arms {
            Some(arms) => format!("add {}, or end with `else`", arms.join(" and ")),
            None if labels.len() == 1 => "add one, or end with `else`".to_owned(),
            None => "add an arm for each, or end with `else`".to_owned(),
        };
        let detail = format!("no arm takes {}", labels.join(" or "));
        self.miswritten(
            SourceCheckError::Type,
            SourceCheckCode::MissingArm,
            detail,
            fix,
        )
    }

    /// An arm that takes `case` of a union, when its name and fields are enough to write one.
    fn arm_for(&self, case: SourceType) -> Option<String> {
        let SourceType::Aggregate { id } = case else {
            return None;
        };
        let schema = self.module.instances[id as usize].schema();
        let layout = &self.module.layouts[schema].schema;
        if layout.name.ends_with(sums::NUMBER_SUFFIX) {
            return None;
        }
        let names: Vec<&str> = layout.fields.iter().map(|f| f.name.as_str()).collect();
        let (name, dot) = match layout.name.split_once('.') {
            Some((_, text)) if text.starts_with('\'') => (text, ""),
            Some((_, case)) => (case, "."),
            None if names.is_empty() || names.contains(&"") => return None,
            None => (layout.name.as_str(), ""),
        };
        let fields = match names.as_slice() {
            [] => String::new(),
            [""] => "(value)".to_owned(),
            names if names.contains(&"") => return None,
            names => format!("({})", names.join(", ")),
        };
        Some(format!("`{dot}{name}{fields} then ...`"))
    }

    /// `subject` is asked which case it is, and has none.
    pub(in crate::source_check) fn no_cases(&self, kind: SourceCheckError, subject: Value) -> Flaw {
        let found = self.type_phrase(subject.ty);
        let fix = match subject.ty {
            SourceType::Integer { .. } => "compare the number instead, as in `count > 0`",
            _ => "ask this of a value whose type is written with `or`",
        };
        self.miswritten(
            kind,
            SourceCheckCode::NotAUnion,
            format!("{found} has no cases to tell apart"),
            fix,
        )
    }

    pub(in crate::source_check) fn case_wanted(
        &self,
        kind: SourceCheckError,
        subject: Value,
        at: SpanId,
    ) -> Flaw {
        let whole = subject.sum.map_or(subject.ty, |id| SourceType::Sum { id });
        let message = format!("this is not a case of {}", self.type_phrase(whole));
        let fix = match subject.sum.is_none() && self.is_range(subject.ty) {
            true => "compare the number instead, as in `when n = 0 then 1 else 2`",
            false => "write the arm as `.Name then ...`",
        };
        self.miswritten(kind, SourceCheckCode::UnknownCase, message, fix)
            .at(at)
    }
}
