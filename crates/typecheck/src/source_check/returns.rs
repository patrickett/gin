//! Returns have one optional expression; bare lists are ordinary sequence expressions.
use super::*;
use aggregates::EvalTask;

impl<'a> Checker<'a> {
    pub(super) fn return_tasks(
        &mut self,
        returned: &'a ReturnStatement,
        expected: Option<SourceType>,
        pending: &mut Vec<EvalTask<'a>>,
    ) -> Result<()> {
        if let Some(value) = &returned.value {
            pending.push(Self::lend_task(value, expected, self.proof.result_borrow));
        } else {
            pending.push(EvalTask::Unit);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn returned(source: &mut SourceFile) -> &mut ReturnStatement {
        let Item::Binding(binding) = &mut source.items[0].value else {
            unreachable!()
        };
        let Expr::Block(block) = &mut binding.value.as_mut().unwrap().expression.value else {
            unreachable!()
        };
        let Statement::Return(returned) = &mut block.statements[0].value else {
            unreachable!()
        };
        returned
    }

    #[test]
    fn bare_and_parenthesized_sequences_infer_the_same_positional_views() {
        let mut results = Vec::new();
        for text in ["f(): return 1, 2\n", "f(): return (1, 2)\n"] {
            let mut source = parser::parse_strict(text).unwrap();
            let value = returned(&mut source).value.as_ref().unwrap().clone();
            let mut checker = Checker::new(&source, crate::Limits::default());
            let result = checker.evaluate(&value, None).unwrap();
            let owner = result.owner.unwrap();
            assert_eq!(checker.proof.owners[owner].slots, [0, 1]);
            let SourceType::Sequence { id } = result.ty else {
                unreachable!()
            };
            results.push(checker.module.instances[id as usize].arguments.clone());
        }
        assert_eq!(results[0], results[1]);
    }
}
