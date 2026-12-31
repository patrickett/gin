//! Moves: where a value went before it was used again, and values that went nowhere.
use super::*;

const END_IT: &str = "end it or move it before then";

impl<'a> Checker<'a> {
    pub(in crate::source_check) fn mark_moved(&mut self, index: usize, at: Option<SpanId>) {
        self.proof.names[index].1.available = false;
        if let Some(at) = at.or(self.visiting) {
            self.moves.insert(self.proof.names[index].0, at);
        }
    }

    pub(in crate::source_check) fn already_moved(&mut self, name: &str) -> Flaw {
        if self.visiting.is_some() && self.moves.get(name) == self.visiting.as_ref() {
            return self.moved_in_loop(name);
        }
        self.used_after_move(format!("`{name}`"), self.moves.get(name).copied())
    }

    pub(in crate::source_check) fn used_after_move(
        &self,
        what: String,
        moved: Option<SpanId>,
    ) -> Flaw {
        let support = match moved {
            Some(at) => Support::There(at, "moved here".to_owned()),
            None => Support::Fix("use it before it is moved".to_owned()),
        };
        let explanation = Explanation::new(
            SourceCheckCode::UseAfterMove,
            format!("{what} was already moved"),
            support,
        );
        self.explain_with(SourceCheckError::UseAfterMove, explanation)
    }

    pub(in crate::source_check) fn moved_in_loop(&self, name: &str) -> Flaw {
        let explanation = Explanation::new(
            SourceCheckCode::UseAfterMove,
            "a loop runs this again, and by then the value is gone".to_owned(),
            Support::Here(format!("`{name}` is moved here")),
        );
        let flaw = self.explain_with(SourceCheckError::UseAfterMove, explanation);
        match self.moves.get(name) {
            Some(at) => flaw.at(*at),
            None => flaw,
        }
    }

    /// `error` about `owner`, which a pass of a loop left in another state than it found it.
    pub(in crate::source_check) fn owner_moved_in_loop(
        &mut self,
        error: Flaw,
        owner: usize,
    ) -> Flaw {
        if error == SourceCheckError::Unconsumed {
            return self.left_over(owner, "a pass of this loop ends");
        }
        if error != SourceCheckError::UseAfterMove {
            return error;
        }
        let held = self.proof.names.iter();
        let held = held.filter(|(_, value)| value.owner == Some(owner));
        match held.map(|(name, _)| *name).next() {
            Some(name) => self.moved_in_loop(name),
            None => error,
        }
    }

    /// `name` is empty at the end of one branch only, which `message` says.
    pub(in crate::source_check) fn moved_in_one_branch(
        &mut self,
        name: &str,
        message: String,
    ) -> Flaw {
        let mut explanation = Explanation::new(
            SourceCheckCode::Unconsumed,
            message,
            Support::Fix("move or end it in both branches, or in neither".to_owned()),
        );
        if let Some(at) = self.moves.get(name) {
            explanation
                .related
                .push((*at, format!("`{name}` is moved here")));
        }
        self.explain_with(SourceCheckError::Unconsumed, explanation)
    }

    pub(in crate::source_check) fn slot_moved(&mut self, owner: usize, slot: u32) -> Flaw {
        let held = self.proof.names.iter();
        let held = held.filter(|(_, value)| value.owner == Some(owner));
        let array = held
            .map(|(name, _)| format!("`{name}`"))
            .next()
            .unwrap_or_else(|| "the array".to_owned());
        let moved = self.slot_moves.get(&(owner, slot)).copied();
        self.used_after_move(format!("slot {slot} of {array}"), moved)
    }

    /// `owner` still has to be ended where the function `binding` returns.
    pub(in crate::source_check) fn never_ended(
        &mut self,
        owner: usize,
        binding: &'a Binding,
    ) -> Flaw {
        let held = self.proof.names.iter();
        let held = held.filter(|(_, value)| value.owner == Some(owner) && value.borrow.is_none());
        let Some((name, ty)) = held.map(|(name, value)| (*name, value.ty)).next() else {
            return self.left_over(owner, "the function returns");
        };
        let mut explanation = Explanation::new(
            SourceCheckCode::Unconsumed,
            format!("`{name}` is linear, and still here when the function returns"),
            Support::Fix(END_IT.to_owned()),
        );
        let parameters = diagnostics::declared_parameters(binding);
        let parameters = parameters.map_or(&[][..], |parameters| &parameters.value);
        if let Some(parameter) = parameters.iter().find(|p| p.value.name.value == name) {
            let label = format!("it takes {} here", self.type_phrase(ty));
            explanation.related.push((parameter.span_id, label));
        } else if let Some(at) = self.declared.get(name) {
            explanation.related.push((*at, "bound here".to_owned()));
        }
        self.explain_with(SourceCheckError::Unconsumed, explanation)
    }

    /// `value`, which the function takes or which is part of what it takes, is not ended by it.
    pub(in crate::source_check) fn input_left_over(&self, value: Value) -> Flaw {
        self.miswritten(
            SourceCheckError::Unconsumed,
            SourceCheckCode::Unconsumed,
            format!(
                "this function takes a value of {}, which is linear, and it is still here when the function returns",
                self.type_phrase(value.ty)
            ),
            END_IT,
        )
    }

    /// `owner` still has to be ended where `place`.
    pub(in crate::source_check) fn left_over(&mut self, owner: usize, place: &str) -> Flaw {
        let mut held = self.proof.names.iter();
        let name = held.find(|(_, value)| value.owner == Some(owner) && value.borrow.is_none());
        let ty = self.proof.owners[owner].active;
        self.left_over_named(name.map(|(name, _)| *name), ty, place)
    }

    pub(in crate::source_check) fn left_over_named(
        &mut self,
        name: Option<&str>,
        ty: Option<SourceType>,
        place: &str,
    ) -> Flaw {
        let what = match (name, ty) {
            (Some(name), _) => format!("`{name}` is linear"),
            (None, Some(ty)) => format!(
                "a value of {} is made here and is linear",
                self.type_phrase(ty)
            ),
            (None, None) => "a value made here is linear".to_owned(),
        };
        let mut explanation = Explanation::new(
            SourceCheckCode::Unconsumed,
            format!("{what}, and still here when {place}"),
            Support::Fix(END_IT.to_owned()),
        );
        if let Some(at) = name.and_then(|name| self.declared.get(name)) {
            explanation.related.push((*at, "bound here".to_owned()));
        }
        self.explain_with(SourceCheckError::Unconsumed, explanation)
    }

    pub(in crate::source_check) fn still_holds(&mut self, name: &str, held: Value) -> Flaw {
        let explanation = Explanation::new(
            SourceCheckCode::OverwriteLinear,
            format!(
                "`{name}` still holds {}, which is linear, and assigning here would drop it",
                self.type_phrase(held.ty)
            ),
            Support::Fix(format!("end or move `{name}` first")),
        );
        self.explain_with(SourceCheckError::OverwriteLinear, explanation)
    }

    pub(in crate::source_check) fn drops_linear(&self) -> Flaw {
        self.miswritten(
            SourceCheckError::OverwriteLinear,
            SourceCheckCode::OverwriteLinear,
            "this would drop the linear value that is there",
            "end it or move it out first",
        )
    }

    pub(in crate::source_check) fn linear_field(
        &mut self,
        field: &'a Expression,
        held: Value,
    ) -> Flaw {
        let explanation = Explanation::new(
            SourceCheckCode::CopyOfLinear,
            format!(
                "`{}` holds {}, which is linear, so reading it cannot copy it",
                self.quoted(field),
                self.type_phrase(held.ty)
            ),
            Support::Fix(
                "take the record apart with `is` to move it out, or lend it to a call".to_owned(),
            ),
        );
        self.explain_with(SourceCheckError::MoveOutOfBorrow, explanation)
    }

    pub(in crate::source_check) fn linear_element(&mut self, array: Value) -> Flaw {
        let element = self.array_layout(array.ty).map(|(element, _)| element);
        let element = element.map_or("an element".to_owned(), |ty| self.type_phrase(ty));
        let detail =
            format!("{element} is linear, so it cannot be moved or copied out of this array");
        let fix = "lend the element to a call instead".to_owned();
        self.explain(
            SourceCheckError::MoveOutOfBorrow,
            SourceCheckCode::MoveOutOfBorrow,
            detail,
            Support::Fix(fix),
        )
    }

    pub(in crate::source_check) fn lent_twice(
        &mut self,
        first: &'a Expression,
        second: &'a Expression,
    ) -> Flaw {
        let (one, other) = (self.quoted(first), self.quoted(second));
        let clash = if one == other {
            format!("`{one}` is given again")
        } else {
            format!("`{other}` can be the same place as `{one}`")
        };
        let explanation = Explanation::new(
            SourceCheckCode::BorrowConflict,
            format!("{clash}, and this call may change or take it"),
            Support::There(first.span_id, "first given here".to_owned()),
        );
        self.explain_with(SourceCheckError::BorrowConflict, explanation)
            .at(second.span_id)
    }

    /// `detail` cannot be done while `loan` is held.
    pub(in crate::source_check) fn while_lent(&self, detail: String, loan: loans::LoanRef) -> Flaw {
        let mut names = self.proof.names.iter();
        let holder = names.find(|(name, held)| held.borrow == Some(loan) && !name.is_empty());
        let holder = holder.map(|(name, _)| *name);
        let until = holder.map_or("the borrow".to_owned(), |name| format!("`{name}`"));
        let fix = format!("do this after the last use of {until}");
        let mut explanation =
            Explanation::new(SourceCheckCode::BorrowConflict, detail, Support::Fix(fix));
        if let Some((name, at)) = holder.and_then(|name| Some((name, self.declared.get(name)?))) {
            let label = format!("`{name}` borrows it here");
            explanation.related.push((*at, label));
        }
        self.explain_with(SourceCheckError::BorrowConflict, explanation)
    }

    pub(in crate::source_check) fn element_still_there(&self) -> Flaw {
        let detail = "the element here must be ended, and this would drop it".to_owned();
        let fix = "end it or move it out first".to_owned();
        self.explain(
            SourceCheckError::OverwriteLinear,
            SourceCheckCode::OverwriteLinear,
            detail,
            Support::Fix(fix),
        )
    }
}
