//! Something written where the language takes something else.
use super::*;

impl<'a> Checker<'a> {
    pub(in crate::source_check) fn misplaced_return(&mut self) -> Flaw {
        let explanation = Explanation::new(
            SourceCheckCode::MisplacedReturn,
            "a `when` that returns cannot stand here".to_owned(),
            Support::Fix("move it to the function's own block, with something after it".to_owned()),
        );
        self.explain_with(SourceCheckError::Unsupported, explanation)
    }

    pub(in crate::source_check) fn return_in_sequence_loop(&mut self) -> Flaw {
        self.explain(
            SourceCheckError::Unsupported,
            SourceCheckCode::MisplacedReturn,
            "a loop over a sequence takes all of it, so it cannot `return`".to_owned(),
            Support::Fix(
                "loop over the numbers of its slots instead, which may `return`".to_owned(),
            ),
        )
    }

    pub(in crate::source_check) fn wrap_misplaced(&self) -> Flaw {
        self.miswritten(
            SourceCheckError::WrapTarget,
            SourceCheckCode::MisplacedAttribute,
            "`#wrap` applies only to a named integer domain",
            "put `#wrap` above a type such as `Name is in 0 to 255`",
        )
    }

    pub(in crate::source_check) fn unrestricted_misplaced(&self) -> Flaw {
        self.miswritten(
            SourceCheckError::UnrestrictedTarget,
            SourceCheckCode::MisplacedAttribute,
            "`#unrestricted` applies only to a range type, a record or a union",
            "put `#unrestricted` on the line before such a type",
        )
    }

    /// `attribute` marks a function, and none follows it.
    pub(in crate::source_check) fn marks_nothing(&self, attribute: &str) -> Flaw {
        self.miswritten(
            SourceCheckError::Malformed,
            SourceCheckCode::MisplacedAttribute,
            format!("`{attribute}` marks the function after it, and none follows"),
            format!("put `{attribute}` on the line before a function"),
        )
    }

    pub(in crate::source_check) fn type_wanted(&self, kind: SourceCheckError, at: SpanId) -> Flaw {
        let fix = "write a type, or a range such as `in 0 to 9`";
        self.miswritten(
            kind,
            SourceCheckCode::NotAType,
            "a type is expected here",
            fix,
        )
        .at(at)
    }

    pub(in crate::source_check) fn type_argument_wanted(
        &self,
        kind: SourceCheckError,
        at: SpanId,
    ) -> Flaw {
        let fix = "write only the type, as in `Name(Type)`";
        self.miswritten(
            kind,
            SourceCheckCode::NamedArgument,
            "a type argument has no name",
            fix,
        )
        .at(at)
    }

    pub(in crate::source_check) fn argument_named(
        &self,
        kind: SourceCheckError,
        at: SpanId,
    ) -> Flaw {
        let message = "a function takes its arguments in order, without names";
        self.miswritten(
            kind,
            SourceCheckCode::NamedArgument,
            message,
            "write only the value",
        )
        .at(at)
    }

    pub(in crate::source_check) fn range_wanted(&self, kind: SourceCheckError, at: SpanId) -> Flaw {
        let fix = "write its two ends, as in `in 0 to 9`";
        self.miswritten(
            kind,
            SourceCheckCode::InvalidRange,
            "`in` takes a range, and this is not one",
            fix,
        )
        .at(at)
    }

    pub(in crate::source_check) fn number_parameter_wanted(
        &self,
        kind: SourceCheckError,
        at: SpanId,
    ) -> Flaw {
        let message = "a number parameter is declared with a range, and this is not one";
        self.miswritten(
            kind,
            SourceCheckCode::InvalidRange,
            message,
            "write one, as in `in 0 to 9`",
        )
        .at(at)
    }

    pub(in crate::source_check) fn claim_wanted(&self, kind: SourceCheckError, at: SpanId) -> Flaw {
        let message = "a comparison is expected here";
        self.miswritten(
            kind,
            SourceCheckCode::UnsupportedClaim,
            message,
            "write one, as in `count > 0`",
        )
        .at(at)
    }

    pub(in crate::source_check) fn self_claim_wanted(
        &self,
        kind: SourceCheckError,
        at: SpanId,
    ) -> Flaw {
        let message = "a claim about a range type compares `self` with a constant";
        let fix = "write it as in `self > 0` or `self % 4 = 0`";
        self.miswritten(kind, SourceCheckCode::UnsupportedClaim, message, fix)
            .at(at)
    }

    pub(in crate::source_check) fn query_wanted(
        &self,
        kind: SourceCheckError,
        query: &Expression,
    ) -> Flaw {
        let Expr::Query { name, .. } = &query.value else {
            return Flaw::unexplained(SourceCheckError::Malformed);
        };
        let name = &name.value;
        let flaw = if matches!(name.as_str(), "size" | "alignment") {
            let fix = format!("write it as `#{name}(Type)`");
            self.miswritten(
                kind,
                SourceCheckCode::InvalidQuery,
                format!("`#{name}` takes one type"),
                fix,
            )
        } else {
            let fix = "a value can ask for `#size(Type)` or `#alignment(Type)`";
            self.miswritten(
                kind,
                SourceCheckCode::InvalidQuery,
                format!("`#{name}` gives no value here"),
                fix,
            )
        };
        flaw.at(query.span_id)
    }
}
