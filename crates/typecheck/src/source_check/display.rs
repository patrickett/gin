use super::*;

/// A type of a checked file as source would write it. A type parameter is named from
/// `type_parameters`, and numbered where that does not name it.
pub fn show_type(file: &CheckedSourceFile, ty: SourceType, type_parameters: &[String]) -> String {
    let all = |ids: &[SourceType]| {
        ids.iter()
            .map(|t| show_type(file, *t, type_parameters))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match ty {
        SourceType::Unit => "()".to_owned(),
        SourceType::Integer { lower, upper } => format!("{lower} to {upper}"),
        SourceType::Generic { index } => type_parameters
            .get(index as usize)
            .cloned()
            .unwrap_or_else(|| format!("type parameter {index}")),
        SourceType::Aggregate { id }
        | SourceType::Sum { id }
        | SourceType::Array { id }
        | SourceType::Sequence { id }
        | SourceType::Function { id } => {
            use CheckedSourceInstanceHead as Head;
            let Some(instance) = file.instances.get(id as usize) else {
                return "?".to_owned();
            };
            match instance.head {
                Head::Nominal { schema } => {
                    let name = file
                        .aggregates
                        .get(schema as usize)
                        .map_or("?", |a| a.name.as_str());
                    if instance.arguments.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{name}({})", all(&instance.arguments))
                    }
                }
                Head::Array { extent } => format!("[{}; {extent}]", all(&instance.arguments)),
                Head::Slice | Head::Sized => format!(
                    "[{}; n]",
                    all(&instance.arguments[..1.min(instance.arguments.len())])
                ),
                Head::Sequence => format!("seq({})", all(&instance.arguments)),
                Head::Function => match instance.arguments.split_last() {
                    Some((result, taken)) => format!(
                        "({}) {}",
                        all(taken),
                        show_type(file, *result, type_parameters)
                    ),
                    None => "function".to_owned(),
                },
            }
        }
    }
}
