//! Heterogeneous fixed positions share arrays' sparse original child ledger.
use super::*;
use aggregates::EvalTask;
use contracts::{Layout, Origin};

/// The tokens of a gap between two nodes, summarized.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Gap {
    pub commas: usize,
    pub newline: bool,
    /// The gap ends inside a `--` comment: its line break lies beyond the gap.
    pub open_comment: bool,
}

impl<'a> Checker<'a> {
    pub(super) fn sequence_type(&mut self, elements: Vec<SourceType>) -> Result<SourceType> {
        self.intern_instance(CheckedSourceInstanceHead::Sequence, elements)
    }

    /// The record a function with several named results returns, if `ty` is one.
    pub(super) fn is_anonymous_record(&self, ty: SourceType) -> bool {
        let SourceType::Aggregate { id } = ty else {
            return false;
        };
        let schema = self.module.instances[id as usize].schema();
        self.module
            .anonymous_records
            .iter()
            .any(|(_, layout)| *layout == schema)
    }

    /// The layout of the record `binding` returns, built from its named results on first use.
    pub(super) fn anonymous_record(
        &mut self,
        binding: &'a Binding,
        fields: Vec<(String, SourceType)>,
    ) -> Result<SourceType> {
        let key = binding as *const Binding as usize;
        let owner = match self.proof.receiver_schema {
            Some(schema) => format!(
                "{}.{}",
                self.module.schemas[schema].name.value, binding.name.value
            ),
            None => binding.name.value.clone(),
        };
        let stable = format!("{owner}#record");
        self.anonymous_record_keyed(
            key,
            format!("{}.result", binding.name.value),
            stable,
            fields,
        )
    }

    /// The stable key of the next labeled-array record made in the function being checked.
    pub(super) fn labeled_record_key(&self) -> String {
        let prefix = format!("{}#labeled#", self.module.current_function);
        let count = self
            .module
            .layouts
            .iter()
            .filter(|layout| {
                layout
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with(&prefix))
            })
            .count();
        format!("{prefix}{count}")
    }

    /// The record type of exactly these fields, one per `key` (a binding, or a labeled array).
    pub(super) fn anonymous_record_keyed(
        &mut self,
        key: usize,
        name: String,
        stable: String,
        fields: Vec<(String, SourceType)>,
    ) -> Result<SourceType> {
        let existing = self
            .module
            .anonymous_records
            .iter()
            .find(|(other, _)| *other == key)
            .map(|(_, layout)| *layout);
        let layout = match existing {
            Some(layout) => layout,
            None => {
                self.charge(fields.len() + self.module.layouts.len())?;
                let layout = self.module.layouts.len();
                let owned = self.module.anonymous_records.len();
                let origin = Origin {
                    module: self.module.origin.clone(),
                    declaration: self.module.schemas.len()
                        + self.module.union_variants.len()
                        + owned,
                };
                let linear = fields
                    .iter()
                    .any(|(_, ty)| !matches!(ty, SourceType::Integer { .. } | SourceType::Unit));
                self.module.layouts.push(Layout {
                    is_case: false,
                    origin,
                    schema: CheckedSourceAggregate {
                        name,
                        parameters: self
                            .proof
                            .generics
                            .iter()
                            .map(|name| (*name).to_owned())
                            .collect(),
                        fields: fields
                            .into_iter()
                            .map(|(name, ty)| CheckedSourceField {
                                name,
                                ty,
                                private: false,
                                borrow: None,
                                length: None,
                            })
                            .collect(),
                        variants: Vec::new(),
                        capability: if linear {
                            Capability::Linear
                        } else {
                            Capability::Unrestricted
                        },
                        kind: AggregateKind::Record,
                        wrapping: false,
                        defaults: Vec::new(),
                        bounds: Vec::new(),
                        provides: Vec::new(),
                        borrowing: Borrowing::None,
                        numbers: Vec::new(),
                        domain_claims: Vec::new(),
                        discriminant: None,
                    },
                    constraints: Vec::new(),
                    key: Some(stable),
                });
                self.module.anonymous_records.push((key, layout));
                layout
            }
        };
        let arguments = (0..self.proof.generics.len())
            .map(|index| SourceType::Generic {
                index: index as u32,
            })
            .collect();
        self.instance(layout, arguments)
    }

    /// The type of position `slot` of a sequence, an array, or an anonymous record.
    fn slot_type(&mut self, ty: SourceType, slot: u32) -> Result<SourceType> {
        if let SourceType::Aggregate { id } = ty
            && self.is_anonymous_record(ty)
        {
            let fields = self.instance_fields(id)?;
            return fields
                .get(slot as usize)
                .copied()
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type));
        }
        self.position_type(ty, slot)
    }

    pub(super) fn position_count(&self, ty: SourceType) -> Result<u32> {
        match ty {
            SourceType::Array { .. } => Ok(self.array_layout(ty)?.1),
            SourceType::Sequence { id } => {
                let instance = &self.module.instances[id as usize];
                assert_eq!(instance.head, CheckedSourceInstanceHead::Sequence);
                assert!(!instance.arguments.is_empty());
                u32::try_from(instance.arguments.len())
                    .map_err(|_| Flaw::unexplained(SourceCheckError::Budget))
            }
            _ => Err(Flaw::unexplained(SourceCheckError::Type)),
        }
    }

    pub(super) fn position_type(&self, ty: SourceType, slot: u32) -> Result<SourceType> {
        if slot >= self.position_count(ty)? {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        }
        match ty {
            SourceType::Array { .. } => Ok(self.array_layout(ty)?.0),
            SourceType::Sequence { id } => {
                Ok(self.module.instances[id as usize].arguments[slot as usize])
            }
            _ => unreachable!("only structural positions have a count"),
        }
    }

    pub(super) fn numeric_select_index(
        &mut self,
        select: &'a NumericSelectExpression,
    ) -> Result<I256> {
        if !matches!(select.index.value, Expr::Literal(LiteralKind::Integer, _)) {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        }
        let text = literal_spelling(&select.index)?;
        self.integer(text, false)
    }

    pub(super) fn sequence_tasks(
        &mut self,
        elements: &'a [Expression],
        expected: Option<SourceType>,
        pending: &mut Vec<EvalTask<'a>>,
    ) -> Result<()> {
        self.charge(elements.len() + 1)?;
        match expected {
            Some(SourceType::Unit) if elements.is_empty() => {}
            Some(ty @ SourceType::Sequence { .. })
                if self.position_count(ty)? as usize == elements.len() => {}
            Some(SourceType::Aggregate { id })
                if self.is_anonymous_record(SourceType::Aggregate { id })
                    && self.instance_fields(id)?.len() == elements.len() => {}
            Some(wanted) => {
                let count = explain::counted(elements.len(), "value");
                let explanation = self.misfit(wanted, format!("a sequence of {count}"), None);
                return Err(self.explain_with(SourceCheckError::Type, explanation));
            }
            None => {}
        }
        pending.push(EvalTask::Sequence(elements.len(), expected));
        for (slot, child) in elements.iter().enumerate().rev() {
            let ty = expected
                .map(|ty| self.slot_type(ty, slot as u32))
                .transpose()?;
            pending.push(EvalTask::Expression(child, ty, false));
        }
        Ok(())
    }

    pub(super) fn sequence_pack(
        &mut self,
        mut children: Vec<Value>,
        expected: Option<SourceType>,
    ) -> Result<Value> {
        // `return a, b` where the function returns the record of its named results.
        if let Some(ty @ SourceType::Aggregate { id }) = expected
            && self.is_anonymous_record(ty)
        {
            let typed = self.instance_fields(id)?;
            if typed.len() != children.len() {
                return Err(Flaw::unexplained(SourceCheckError::Type));
            }
            for (child, field) in children.iter_mut().zip(&typed) {
                *child = self.view_as(*child, *field)?;
                self.release(*child)?;
            }
            let value = self.fresh_value(ty)?;
            let owner = value
                .owner
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
            self.proof.owners[owner].children = children;
            self.proof.owners[owner].materialized = true;
            self.obligate(owner);
            return Ok(value);
        }
        if children.is_empty() {
            assert!(expected.is_none() || expected == Some(SourceType::Unit));
            return Ok(Value::unit());
        }
        let count = u32::try_from(children.len())
            .map_err(|_| Flaw::unexplained(SourceCheckError::Budget))?;
        self.charge(children.len() * 2)?;
        let mut elements = Vec::new();
        for (slot, child) in children.iter_mut().enumerate() {
            let ty = match expected {
                Some(ty) => self.position_type(ty, slot as u32)?,
                None => arrays::array_element_view(*child),
            };
            *child = self.view_as(*child, ty)?;
            self.release(*child)?;
            elements.push(ty);
        }
        let ty = self.sequence_type(elements)?;
        let value = self.fresh_value(ty)?;
        let owner = value
            .owner
            .expect("positive sequences own their positional root");
        self.proof.owners[owner].slots = (0..count).collect();
        self.proof.owners[owner].children = children;
        self.proof.owners[owner].materialized = true;
        self.obligate(owner);
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsed_sequence_and_group_comments_keep_their_distinct_syntax() {
        let text = concat!(
            "f(element Type, value element) (element,):\n",
            "  return ( -- before the element\n",
            "    ( -- before the group child\n",
            "      value -- after the group child\n",
            "    ), -- after the comma\n",
            "  )\n",
            "unit() (): return ( -- no element\n",
            ")\n",
        );
        let source = parser::parse_strict(text).unwrap();
        assert!(check_file(&source, crate::Limits::default()).is_ok());
    }

    #[test]
    fn sequence_heads_are_heterogeneous_and_share_the_type_arena() {
        let source = parser::parse_strict("").unwrap();
        let mut checker = Checker::new(&source, crate::Limits::default());
        let generic = SourceType::Generic { index: 0 };
        let integer = Value::integer(I256::ZERO, I256::ONE).ty;
        assert_eq!(checker.sequence_type(vec![]).unwrap(), SourceType::Unit);
        assert!(checker.module.instances.is_empty());
        let sequence = checker.sequence_type(vec![generic, integer]).unwrap();
        let repeated = checker.sequence_type(vec![generic, integer]).unwrap();
        assert_eq!(sequence, repeated);
        let array = checker.array_type(generic, 2).unwrap();
        assert_ne!(sequence, array);
        assert_eq!(checker.position_type(sequence, 0).unwrap(), generic);
        assert_eq!(checker.position_type(sequence, 1).unwrap(), integer);
        assert_eq!(
            checker.position_type(sequence, 2),
            Err(Flaw::unexplained(SourceCheckError::Type))
        );
        let narrower = checker
            .sequence_type(vec![generic, Value::integer(I256::ONE, I256::ONE).ty])
            .unwrap();
        assert!(checker.compatible(sequence, narrower).is_ok());
        assert_eq!(
            checker.compatible(narrower, sequence).unwrap_err(),
            SourceCheckError::Type
        );
        assert_eq!(
            checker.compatible(array, sequence).unwrap_err(),
            SourceCheckError::Type
        );
    }

    #[test]
    fn sparse_sequence_origins_are_not_hypothetical_output_owners() {
        let source = parser::parse_strict("").unwrap();
        let mut checker = Checker::new(&source, crate::Limits::default());
        let generic = SourceType::Generic { index: 0 };
        let integer = Value::integer(I256::ZERO, I256::ONE).ty;
        let ty = checker.sequence_type(vec![generic, integer]).unwrap();
        let value = checker.input_value(ty).unwrap();
        checker.proof.names.push(("values", value));
        let inputs = checker.summary_inputs().unwrap();
        let summary = checker.summarize(&inputs, Some(value)).unwrap();
        assert_eq!(checker.proof.owners.len(), 1);
        assert_eq!(summary.inputs.len(), 1);
        assert_eq!(summary.outputs.len(), 1);
        assert_eq!(summary.outputs[0].input, Some(0));
        assert!(summary.inputs[0].children.is_empty());
        let scalar = checker.array_child(value, 1).unwrap();
        let repeated = checker.array_child(value, 1).unwrap();
        assert_eq!(scalar.identity, repeated.identity);
        assert_eq!(checker.proof.owners.len(), 1);
        let child = checker.array_child(value, 0).unwrap();
        assert_eq!(checker.proof.owners.len(), 2);
        let repeated = checker.array_child(value, 0).unwrap();
        assert_eq!(child.owner, repeated.owner);
        let inputs = checker.summary_inputs().unwrap();
        assert_eq!(inputs.nodes[0].slots, [0, 1]);
        assert_eq!(inputs.nodes.len(), 3);
    }

    #[test]
    fn sequence_inference_keeps_scalar_domains_and_original_owners() {
        let source = parser::parse_strict("").unwrap();
        let mut checker = Checker::new(&source, crate::Limits::default());
        let scalar = checker
            .fresh_value(Value::integer(I256::ZERO, I256::ONE).ty)
            .unwrap();
        checker.guard_integer(scalar, I256::ZERO).unwrap();
        let narrowed = checker.scalar_facts(scalar).unwrap();
        let owned = checker
            .input_value(SourceType::Generic { index: 0 })
            .unwrap();
        let sequence = checker.sequence_pack(vec![narrowed, owned], None).unwrap();
        let scalar_child = checker.array_child(sequence, 0).unwrap();
        assert_eq!(scalar_child.identity, scalar.identity);
        assert_eq!(scalar_child.integer_domain, scalar.integer_domain);
        assert_eq!(
            (scalar_child.lower, scalar_child.upper),
            (I256::ZERO, I256::ZERO)
        );
        let owned_child = checker.array_child(sequence, 1).unwrap();
        assert_eq!(owned_child.owner, owned.owner);
        assert_eq!(owned_child.identity, owned.identity);
        assert!(!checker.proof.owners[sequence.owner.unwrap()].owed.drained);
    }

    #[test]
    fn mixed_projection_spellings_copy_scalars_and_transfer_owned_positions_once() {
        let source =
            parser::parse_strict("a: values.0\nb: values.[0]\nc: values.1\nd: values.[1]\n")
                .unwrap();
        let mut checker = Checker::new(&source, crate::Limits::default());
        let ty = checker
            .sequence_type(vec![
                Value::integer(I256::ZERO, I256::ONE).ty,
                SourceType::Generic { index: 0 },
            ])
            .unwrap();
        let root = checker.input_value(ty).unwrap();
        checker.insert("values", root).unwrap();
        let mut returned = Vec::new();
        for item in &source.items {
            let Item::Binding(binding) = &item.value else {
                unreachable!()
            };
            returned.push(checker.evaluate(&binding.value.as_ref().unwrap().expression, None));
        }
        let first = returned[0].as_ref().unwrap();
        let repeated = returned[1].as_ref().unwrap();
        assert_eq!(first.identity, repeated.identity);
        assert_eq!(first.integer_domain, repeated.integer_domain);
        assert!(returned[2].is_ok());
        assert!(matches!(
            returned[3],
            Err(Flaw {
                kind: SourceCheckError::UseAfterMove,
                ..
            })
        ));
        assert_eq!(
            checker.array_complete(root).unwrap_err(),
            SourceCheckError::UseAfterMove
        );
        let owner = root.owner.unwrap();
        assert_eq!(checker.proof.owners[owner].owed.moved, [1]);
        assert!(!checker.proof.owners[owner].owed.drained);
        assert!(checker.proof.owners[owner].owed.live);
    }

    #[test]
    fn recursive_sequence_views_survive_inference_opaque_calls_and_import_compaction() {
        let library_text = concat!(
            "Big is .A or .B or .C\nFlag is Seen\n",
            "Box(element) has value element\n",
            "opaque(element Type, value element) element: return value\n",
            "make() (Big, [Big; 1], (Big,)): return (.A, [.A], (.A,))\n",
        );
        let library_source = parser::parse_strict(library_text).unwrap();
        let library =
            check_module("library", &library_source, &[], crate::Limits::default()).unwrap();
        drop(library_source);
        let prefix = concat!(
            "library use Big, Flag, Box, opaque, make\n",
            "observe() (Flag, [Big; 1], (Big,)):\n",
            "  wide: make()\n",
            "  carried: opaque((Big, [Big; 1], (Big,)), wide)\n",
            "  boxed: Box(value: carried)\n",
            "  boxed is Box(values)\n",
            "  value: values.0\n",
            "  array: values.[1]\n",
            "  nested: values.2\n",
            "  observed Flag: when value is\n",
            "    .A then .Seen\n",
            "    .B then .Seen\n",
        );
        let incomplete = format!("{prefix}  return (observed, array, nested)\n");
        let source = parser::parse_strict(&incomplete).unwrap();
        assert_eq!(
            check_module("client", &source, &[&library], crate::Limits::default()).unwrap_err(),
            SourceCheckError::Type
        );
        let complete = format!("{prefix}    .C then .Seen\n  return (observed, array, nested)\n");
        let source = parser::parse_strict(&complete).unwrap();
        let client =
            check_module("client", &source, &[&library], crate::Limits::default()).unwrap();
        assert_eq!(client.summaries("observe").len(), 1);
    }

    #[test]
    fn nested_array_sequence_views_preserve_declared_sum_coverage() {
        for (big, literal, extraction) in [
            (
                "([Big; 1],)",
                "([.A],)",
                "  row: values.0\n  value: row.[0]\n",
            ),
            (
                "[(Big,); 1]",
                "[(.A,)]",
                "  row: values.[0]\n  value: row.0\n",
            ),
            ("((Big,),)", "((.A,),)", "  row: values.0\n  value: row.0\n"),
        ] {
            let library_text = format!(
                "Big is .A or .B or .C\nFlag is .Seen\n\
                 Box(element) has value element\n\
                 make() {big}: return {literal}\n"
            );
            let source = parser::parse_strict(&library_text).unwrap();
            let library = check_module("library", &source, &[], crate::Limits::default()).unwrap();
            let bindings = concat!(
                "  wide: make()\n",
                "  boxed: Box(value: wide)\n",
                "  boxed is Box(values)\n",
            );
            let prefix = format!(
                "library use Big, Flag, Box, make\nobserve() Flag:\n\
                 {bindings}{extraction}  seen Flag: when value is\n    .A then .Seen\n    .B then .Seen\n"
            );
            let source = parser::parse_strict(&format!("{prefix}  return seen\n")).unwrap();
            assert_eq!(
                check_module("client", &source, &[&library], crate::Limits::default()).unwrap_err(),
                SourceCheckError::Type
            );
            let complete = format!("{prefix}    .C then .Seen\n  return seen\n");
            let source = parser::parse_strict(&complete).unwrap();
            let client =
                check_module("client", &source, &[&library], crate::Limits::default()).unwrap();
            assert_eq!(client.summaries("observe").len(), 1);
        }
    }
}
