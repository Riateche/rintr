//! Rendering a [`Body`] as Rust-like source.
//!
//! This exists to be read. The lowering does a lot -- lifting operands into temporaries,
//! turning value-bearing exits into assignments, inserting drops -- and reading the result as
//! something close to Rust is far easier than diffing behaviour through execution or squinting
//! at `{:#?}`.
//!
//! It is not valid Rust and does not try to be: `drop x;` is a statement, and locals that
//! shadow each other are disambiguated with a `_n` suffix.

use {
    crate::{
        definitions::{ConstDefinition, FieldsDefinitionKind, StructOrVariantDefinition},
        execution::{
            Block, Body, Statement,
            place::{Operand, Place, Projection},
            rvalue::{AggregateKind, Callee, Rvalue},
            statement::{Arm, Guard},
        },
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
        type_check::{Label, LocalId, Pattern},
    },
    indexmap::IndexMap,
    itertools::Itertools,
    quote::ToTokens,
    std::{
        cell::RefCell,
        collections::HashSet,
        fmt::{self, Display, Write},
    },
};

/// The name shown for the body's return place, whatever its generated ident happens to be.
const RETURN_PLACE_NAME: &str = "_return";

pub struct BodyDisplay<'a> {
    body: &'a Body,
    names: IndexMap<LocalId, String>,
    /// The consts lowering made up that were shown so far, in the order they were met. One
    /// is shown as its position here: its own name is a number that depends on everything
    /// lowered before it.
    promoted: RefCell<Vec<ConstDefinition>>,
}

impl<'a> BodyDisplay<'a> {
    pub fn new(body: &'a Body) -> Self {
        Self {
            names: local_names(body),
            body,
            promoted: RefCell::new(Vec::new()),
        }
    }

    /// The consts that what was displayed calls `promoted0`, `promoted1` and so on.
    pub fn promoted(&self) -> Vec<ConstDefinition> {
        self.promoted.borrow().clone()
    }

    fn promoted_index(&self, definition: &ConstDefinition) -> usize {
        let mut promoted = self.promoted.borrow_mut();
        match promoted.iter().position(|known| known == definition) {
            Some(index) => index,
            None => {
                promoted.push(definition.clone());
                promoted.len() - 1
            }
        }
    }

    pub fn name(&self, local: &LocalId) -> &str {
        // A local missing from the table means the body was built inconsistently; say so
        // rather than rendering something that looks fine.
        self.names
            .get(local)
            .map(String::as_str)
            .unwrap_or("<unknown local>")
    }
}

/// Assign a display name to every local.
///
/// Source names are kept, because that is what makes the output readable. They are not unique
/// -- shadowing and separate blocks reuse them freely -- so any name used more than once gets
/// a `_n` suffix in declaration order. A suffixed name that would collide with a name the
/// program already uses is skipped, so `x`, `x` and `x_1` render as `x_2`, `x_3` and `x_1`
/// rather than two locals both called `x_1`.
fn local_names(body: &Body) -> IndexMap<LocalId, String> {
    let mut counts: IndexMap<String, usize> = IndexMap::new();
    for local in body.locals().keys() {
        *counts.entry(local.ident().to_string()).or_default() += 1;
    }
    let mut taken: HashSet<String> = counts.keys().cloned().collect();
    taken.insert(RETURN_PLACE_NAME.to_owned());

    let mut next_suffix: IndexMap<String, usize> = IndexMap::new();
    let mut names = IndexMap::new();
    for local in body.locals().keys() {
        if local == body.return_place() {
            names.insert(local.clone(), RETURN_PLACE_NAME.to_owned());
            continue;
        }
        let base = local.ident().to_string();
        if counts.get(&base).copied().unwrap_or(0) == 1 {
            names.insert(local.clone(), base);
            continue;
        }
        let suffix = next_suffix.entry(base.clone()).or_default();
        let name = loop {
            *suffix += 1;
            let candidate = format!("{base}_{suffix}");
            if taken.insert(candidate.clone()) {
                break candidate;
            }
        };
        names.insert(local.clone(), name);
    }
    names
}

impl Display for BodyDisplay<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let arguments = self
            .body
            .arguments()
            .iter()
            .map(|local| {
                format!(
                    "{}: {}",
                    self.name(local),
                    TypeOf(self.body.local_type(local))
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            f,
            "fn {}({arguments}) -> {} {{",
            self.body
                .ident()
                .map(|i| i.to_string())
                .unwrap_or_else(|| "_".into()),
            TypeOf(self.body.local_type(self.body.return_place()))
        )?;

        // Declarations first, so a reader can look up any name in one place.
        for (local, declaration) in self.body.locals() {
            if self.body.arguments().contains(local) {
                continue;
            }
            writeln!(f, "    let {}: {};", self.name(local), declaration.type_)?;
        }
        // Only the flags that track part of a local are worth showing: every local has one of
        // its own, which the declarations above already say.
        let nested_flags = self
            .body
            .flags()
            .nested()
            .map(|place| self.place(place))
            .collect::<Vec<_>>();
        if !nested_flags.is_empty() {
            writeln!(f, "    flags {};", nested_flags.iter().format(", "))?;
        }
        if self.body.locals().len() > self.body.arguments().len() || !nested_flags.is_empty() {
            writeln!(f)?;
        }

        self.write_block_body(f, self.body.block(), 1)?;
        write!(f, "}}")
    }
}

impl BodyDisplay<'_> {
    fn write_block_body(
        &self,
        f: &mut fmt::Formatter<'_>,
        block: &Block,
        depth: usize,
    ) -> fmt::Result {
        for statement in &block.statements {
            self.write_statement(f, statement, depth)?;
        }
        if !block.temporaries.is_empty() {
            writeln!(
                f,
                "{}drop {};",
                indent(depth),
                block
                    .temporaries
                    .iter()
                    .rev()
                    .map(|ident| self.name(ident))
                    .format(", "),
            )?;
        }
        Ok(())
    }

    /// A block in statement position: `{ .. }` with its contents indented.
    fn write_nested_block(
        &self,
        f: &mut fmt::Formatter<'_>,
        block: &Block,
        depth: usize,
    ) -> fmt::Result {
        self.write_block_with_tail(f, block, depth, None)
    }

    /// A block whose value is a place, rendered as a trailing expression -- which is how a
    /// `while` condition and a match guard read as Rust rather than as two dangling parts.
    fn write_block_with_tail(
        &self,
        f: &mut fmt::Formatter<'_>,
        block: &Block,
        depth: usize,
        tail: Option<&Operand>,
    ) -> fmt::Result {
        match (block.statements.is_empty(), tail) {
            (true, None) => return write!(f, "{{}}"),
            (true, Some(tail)) => return write!(f, "{{ {} }}", self.operand(tail)),
            _ => {}
        }
        writeln!(f, "{{")?;
        self.write_block_body(f, block, depth + 1)?;
        if let Some(tail) = tail {
            writeln!(f, "{}{}", indent(depth + 1), self.operand(tail))?;
        }
        write!(f, "{}}}", indent(depth))
    }

    fn write_statement(
        &self,
        f: &mut fmt::Formatter<'_>,
        statement: &Statement,
        depth: usize,
    ) -> fmt::Result {
        write!(f, "{}", indent(depth))?;
        match statement {
            Statement::Assign { place, value, .. } => {
                write!(f, "{} = ", self.place(place))?;
                self.write_rvalue(f, value)?;
                writeln!(f, ";")
            }
            Statement::Ascribe { place, type_ } => {
                writeln!(f, "ascribe {}: {};", self.place(place), type_.type_)
            }
            Statement::Bind {
                pattern,
                source,
                else_block,
            } => {
                write!(
                    f,
                    "let {} = {}",
                    syn_source(&pattern.syn_repr),
                    self.operand(source)
                )?;
                if let Some(else_block) = else_block {
                    write!(f, " else ")?;
                    self.write_nested_block(f, else_block, depth)?;
                }
                writeln!(f, ";")
            }
            Statement::If {
                condition,
                then_block,
                else_block,
            } => {
                write!(f, "if {} ", self.operand(condition))?;
                self.write_nested_block(f, then_block, depth)?;
                if let Some(else_block) = else_block {
                    write!(f, " else ")?;
                    self.write_nested_block(f, else_block, depth)?;
                }
                writeln!(f)
            }
            Statement::Loop { label, body } => {
                write!(f, "{}loop ", LabelPrefix(label.as_ref()))?;
                self.write_nested_block(f, body, depth)?;
                writeln!(f)
            }
            Statement::LabeledBlock { label, body } => {
                write!(f, "{}", LabelPrefix(Some(label)))?;
                self.write_nested_block(f, body, depth)?;
                writeln!(f)
            }
            Statement::Match { scrutinee, arms } => {
                writeln!(f, "match {} {{", self.operand(scrutinee))?;
                for arm in arms {
                    self.write_arm(f, arm, depth + 1)?;
                }
                writeln!(f, "{}}}", indent(depth))
            }
            Statement::Break { label, .. } => {
                writeln!(f, "break{};", LabelSuffix(label.as_ref()))
            }
            Statement::Continue { label, .. } => {
                writeln!(f, "continue{};", LabelSuffix(label.as_ref()))
            }
            Statement::Return { .. } => writeln!(f, "return;"),
            Statement::TemporaryFrame {
                statements,
                temporaries,
                ..
            } => {
                writeln!(f, "{{")?;
                for statement in statements {
                    self.write_statement(f, statement, depth + 1)?;
                }
                if !temporaries.is_empty() {
                    writeln!(
                        f,
                        "{}drop {};",
                        indent(depth + 1),
                        temporaries
                            .iter()
                            .rev()
                            .map(|ident| self.name(ident))
                            .format(", "),
                    )?;
                }
                writeln!(f, "{}}}", indent(depth))
            }
        }
    }

    fn write_arm(&self, f: &mut fmt::Formatter<'_>, arm: &Arm, depth: usize) -> fmt::Result {
        write!(f, "{}{}", indent(depth), syn_source(&arm.pattern.syn_repr))?;
        // Show which locals hold the values the pattern compares against; the assignments
        // that fill them are statements before the match, and the link is otherwise
        // invisible.
        let compared = arm.pattern.compared_values();
        if !compared.is_empty() {
            let compared = compared
                .iter()
                .map(|local| self.name(local))
                .collect::<Vec<_>>()
                .join(", ");
            write!(f, " [{compared}]")?;
        }
        if let Some(Guard { block, condition }) = &arm.guard {
            write!(f, " if ")?;
            self.write_block_with_tail(f, block, depth, Some(condition))?;
        }
        write!(f, " => ")?;
        self.write_nested_block(f, &arm.body, depth)?;
        writeln!(f, ",")
    }

    fn write_rvalue(&self, f: &mut fmt::Formatter<'_>, value: &Rvalue) -> fmt::Result {
        match value {
            Rvalue::Place(operand) => write!(f, "{}", self.operand(operand)),
            Rvalue::Ref { place, kind, .. } => {
                let mutable = if kind.is_mutable() { "mut " } else { "" };
                write!(f, "&{mutable}{}", self.operand(place))
            }
            Rvalue::Call {
                callee, arguments, ..
            } => {
                match callee {
                    Callee::Function(function, _) => {
                        write!(f, "{}", scope_path(function.fn_scope_path()))?
                    }
                    Callee::Place(operand) => write!(f, "({})", self.operand(operand))?,
                    Callee::VtableSlot { slot, .. } => write!(f, "vtable[{slot}]")?,
                }
                write!(f, "({})", self.operands(arguments))
            }
            Rvalue::Cast {
                operand, action, ..
            } => write!(f, "{} as {action}", self.operand(operand)),
            Rvalue::Repeat { operand, count } => {
                write!(f, "[{}; {count}]", self.operand(operand))
            }
            Rvalue::Aggregate { kind, operands, .. } => match kind {
                AggregateKind::Tuple => write!(f, "({})", self.operands(operands)),
                AggregateKind::Array => write!(f, "[{}]", self.operands(operands)),
                AggregateKind::StructOrVariant(definition) => {
                    // Operands are in declaration order, so they line up with the
                    // definition's fields and can be shown with their names.
                    let path = aggregate_path(definition);
                    match definition.fields() {
                        FieldsDefinitionKind::Named(fields) => {
                            let fields = fields
                                .keys()
                                .map(|name| name.to_string())
                                .zip(operands.iter().map(|operand| self.operand(operand)))
                                .map(|(name, value)| format!("{name}: {value}"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            write!(f, "{path} {{ {fields} }}")
                        }
                        FieldsDefinitionKind::Unnamed(_) => {
                            write!(f, "{path}({})", self.operands(operands))
                        }
                        FieldsDefinitionKind::Unit => write!(f, "{path}"),
                    }
                }
                AggregateKind::Union {
                    definition,
                    field_index,
                } => {
                    let path = scope_path(definition.union_scope_path());
                    let name = definition
                        .fields()
                        .field_name(*field_index)
                        .ok()
                        .flatten()
                        .map(|name| name.to_string())
                        .unwrap_or_default();
                    write!(f, "{path} {{ {name}: {} }}", self.operands(operands))
                }
            },
            Rvalue::Literal(literal) => write!(f, "{}", literal.to_token_stream()),
            Rvalue::FunctionPointer(function) => {
                write!(f, "{}", scope_path(function.fn_scope_path()))
            }
            Rvalue::Const(definition) => write!(f, "{}", definition.ident()),
            Rvalue::StaticAddress(definition) => write!(f, "&raw {}", definition.ident()),
            Rvalue::ConstAddress(definition) => {
                write!(f, "&raw promoted{}", self.promoted_index(definition))
            }
            Rvalue::ConstParameterValue(value) => write!(f, "{}", value),
        }
    }

    fn operands(&self, operands: &[Operand]) -> String {
        operands
            .iter()
            .map(|operand| self.place(&operand.place))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn operand(&self, operand: &Operand) -> String {
        self.place(&operand.place)
    }

    /// Render an rvalue on its own, the way it reads on the right of an assignment.
    pub fn rvalue<'b>(&'b self, value: &'b Rvalue) -> impl Display + 'b {
        struct RvalueDisplay<'b>(&'b BodyDisplay<'b>, &'b Rvalue);

        impl Display for RvalueDisplay<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.write_rvalue(f, self.1)
            }
        }

        RvalueDisplay(self, value)
    }

    /// Render a pattern as the source wrote it.
    pub fn pattern(&self, pattern: &Pattern) -> String {
        syn_source(&pattern.syn_repr)
    }

    /// Render a place, wrapping in parentheses only where a deref makes it ambiguous.
    pub fn place(&self, place: &Place) -> String {
        let mut output = self.name(&place.local).to_owned();
        for projection in &place.projections {
            match projection {
                Projection::Field { index, name } => match name {
                    Some(name) => {
                        let _ = write!(output, ".{name}");
                    }
                    None => {
                        let _ = write!(output, ".{index}");
                    }
                },
                Projection::Deref | Projection::BoxDeref => output = format!("(*{output})"),
                Projection::Index(index) => {
                    let _ = write!(output, "[{}]", self.place(index));
                }
            }
        }
        output
    }
}

/// A scope path with its unnamed components collapsed.
///
/// `ScopePath`'s own `Display` spells an `impl` block out as its source span, which is
/// accurate and unreadable -- `core::ops::arith::Impl(core.rs:164006:8..164014:9)::add`. For a
/// view meant to be read, `{impl}` carries the same meaning.
fn scope_path(path: &ScopePath) -> String {
    let mut output = path.package_id().display().to_owned();
    for component in path.components() {
        let component = match component {
            ScopePathComponent::Module(ident)
            | ScopePathComponent::Type(ident)
            | ScopePathComponent::Function(ident)
            | ScopePathComponent::Trait(ident) => ident.to_string(),
            ScopePathComponent::Impl(_) => "{impl}".to_owned(),
            ScopePathComponent::Closure(_) => "{closure}".to_owned(),
            ScopePathComponent::Block(_) => "{block}".to_owned(),
            ScopePathComponent::MatchArm { .. } => "{match arm}".to_owned(),
            ScopePathComponent::ForLoop(_) => "{for}".to_owned(),
            ScopePathComponent::IfThen(_) => "{if}".to_owned(),
            ScopePathComponent::WhileLoop(_) => "{while}".to_owned(),
        };
        write!(output, "::{component}").unwrap();
    }
    output
}

/// How an aggregate names itself: the struct's path, or `Enum::Variant`.
fn aggregate_path(definition: &StructOrVariantDefinition) -> String {
    match definition {
        StructOrVariantDefinition::Struct(definition) => scope_path(definition.struct_scope_path()),
        StructOrVariantDefinition::Variant(definition) => {
            let path = definition.path();
            format!("{}::{}", scope_path(&path.enum_scope), path.variant)
        }
    }
}

/// Render syntax the way it was written, undoing the spacing `to_token_stream` inserts
/// around path separators.
fn syn_source(node: &impl ToTokens) -> String {
    node.to_token_stream().to_string().replace(" :: ", "::")
}

fn indent(depth: usize) -> String {
    "    ".repeat(depth)
}

/// A type that may be missing, so a malformed body renders instead of panicking.
struct TypeOf<'a>(Option<&'a Type>);

impl Display for TypeOf<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(type_) => write!(f, "{type_}"),
            None => write!(f, "<unknown type>"),
        }
    }
}

struct LabelPrefix<'a>(Option<&'a Label>);

impl Display for LabelPrefix<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(label) => write!(f, "'{label}: "),
            None => Ok(()),
        }
    }
}

struct LabelSuffix<'a>(Option<&'a Label>);

impl Display for LabelSuffix<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(label) => write!(f, " '{label}"),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{
            definitions::Knowns,
            execution::{Block, BorrowKind, InitFlags, InitFlagsBuilder, Statement},
        },
        proc_macro2::Span,
        syn::Ident,
    };

    fn ident(name: &str) -> Ident {
        Ident::new(name, Span::call_site())
    }

    fn local(name: &str) -> LocalId {
        LocalId::new(ident(name))
    }

    /// A block with a placeholder span for its end.
    fn block(statements: Vec<Statement>, temporaries: Vec<LocalId>) -> Block {
        Block::new(statements, temporaries, Span::call_site())
    }

    /// An operand reading a place, with a placeholder span.
    fn operand(place: Place) -> Operand {
        Operand::new_for_test(place, Span::call_site(), Type::UNIT, true)
    }

    fn assign(place: Place, value: Rvalue) -> Statement {
        Statement::Assign {
            place,
            value,
            span: Span::call_site(),
        }
    }

    fn int(value: &str) -> Rvalue {
        Rvalue::Literal(syn::Lit::Int(syn::LitInt::new(value, Span::call_site())))
    }

    /// One flag per local, which is what is expected for a body that never
    /// moves a field out of anything. The nested flags it would add are exercised by the
    /// lowering integration tests, which have real types to look `Drop` impls up in.
    fn flags(locals: &IndexMap<LocalId, Type>) -> InitFlags {
        let mut builder = InitFlagsBuilder::default();
        for local in locals.keys() {
            builder.insert(&Place::local(local.clone()));
        }
        builder.finish()
    }

    /// A body with `locals` in declaration order; the last one is the return place.
    fn body(
        name: &str,
        arguments: Vec<(LocalId, Type)>,
        extra: Vec<(LocalId, Type)>,
        return_type: Type,
        return_place: LocalId,
        statements: Vec<Statement>,
        block_own_bindings: Vec<LocalId>,
    ) -> Body {
        let mut locals: IndexMap<LocalId, Type> = IndexMap::new();
        for (local, type_) in arguments.iter().chain(&extra) {
            locals.insert(local.clone(), type_.clone());
        }
        locals.insert(return_place.clone(), return_type);
        let block = block(statements, block_own_bindings);
        let flags = flags(&locals);
        Body::new_for_test(
            ident(name),
            locals.clone(),
            arguments.into_iter().map(|(local, _)| local).collect(),
            return_place,
            block,
            flags,
            Knowns::empty(),
        )
        .expect("invalid body")
    }

    #[test]
    fn formats_assignments_and_drops() {
        let x = local("x");
        let temp = local("_temp1");
        let ret = local("_ret");
        let body = body(
            "sum",
            vec![(x.clone(), Type::U32)],
            vec![(temp.clone(), Type::U32)],
            Type::U32,
            ret.clone(),
            vec![
                assign(Place::local(temp.clone()), int("1u32")),
                assign(
                    Place::local(ret),
                    Rvalue::Place(operand(Place::local(temp.clone()))),
                ),
            ],
            vec![temp],
        );
        insta::assert_snapshot!(body.display(), @"
        fn sum(x: u32) -> u32 {
            let _temp1: u32;
            let _return: u32;

            _temp1 = 1u32;
            _return = _temp1;
            drop _temp1;
        }
        ");
    }

    #[test]
    fn formats_places_with_projections() {
        let pair = local("pair");
        let out = local("out");
        let index = local("i");
        let body = body(
            "project",
            vec![
                (
                    pair.clone(),
                    Type::Tuple(crate::type_::TupleType::new(vec![
                        Type::new_ref(Type::U32),
                        Type::U32,
                    ])),
                ),
                (index.clone(), Type::USIZE),
            ],
            vec![(out.clone(), Type::U32)],
            Type::UNIT,
            local("_ret"),
            vec![
                assign(
                    Place::local(out.clone()),
                    Rvalue::Place(operand(
                        Place::local(pair.clone())
                            .project(Projection::unnamed_field(0))
                            .project(Projection::Deref),
                    )),
                ),
                assign(
                    Place::local(out.clone()),
                    Rvalue::Place(operand(
                        Place::local(pair.clone()).project(Projection::Index(Place::local(index))),
                    )),
                ),
                assign(
                    Place::local(out),
                    Rvalue::Ref {
                        place: operand(
                            Place::local(pair).project(Projection::named_field(1, ident("count"))),
                        ),
                        kind: BorrowKind::Mut { two_phase: false },
                        span: Span::call_site(),
                    },
                ),
            ],
            vec![],
        );
        insta::assert_snapshot!(body.display(), @"
        fn project(pair: (&u32, u32), i: usize) -> () {
            let out: u32;
            let _return: ();

            out = (*pair.0);
            out = pair[i];
            out = &mut pair.count;
        }
        ");
    }

    #[test]
    fn formats_control_flow() {
        let cond = local("cond");
        let out = local("out");
        let ret = local("_ret");
        let body = body(
            "control",
            vec![(cond.clone(), Type::BOOL)],
            vec![(out.clone(), Type::U32)],
            Type::U32,
            ret.clone(),
            vec![
                Statement::If {
                    condition: operand(Place::local(cond.clone())),
                    then_block: block(vec![assign(Place::local(out.clone()), int("1u32"))], vec![]),
                    else_block: Some(block(
                        vec![assign(Place::local(out.clone()), int("2u32"))],
                        vec![],
                    )),
                },
                Statement::Loop {
                    label: None,
                    body: block(
                        vec![
                            assign(
                                Place::local(ret),
                                Rvalue::Place(operand(Place::local(out.clone()))),
                            ),
                            Statement::Break {
                                label: None,
                                span: Span::call_site(),
                            },
                        ],
                        vec![],
                    ),
                },
                // `while cond { continue; }` after lowering.
                Statement::Loop {
                    label: None,
                    body: block(
                        vec![
                            assign(Place::local(cond.clone()), int("0u32")),
                            Statement::If {
                                condition: operand(Place::local(cond)),
                                then_block: block(
                                    vec![Statement::Continue {
                                        label: None,
                                        span: Span::call_site(),
                                    }],
                                    vec![],
                                ),
                                else_block: Some(block(
                                    vec![Statement::Break {
                                        label: None,
                                        span: Span::call_site(),
                                    }],
                                    vec![],
                                )),
                            },
                        ],
                        vec![],
                    ),
                },
                Statement::Return {
                    span: Span::call_site(),
                },
            ],
            vec![],
        );
        insta::assert_snapshot!(body.display(), @"
        fn control(cond: bool) -> u32 {
            let out: u32;
            let _return: u32;

            if cond {
                out = 1u32;
            } else {
                out = 2u32;
            }
            loop {
                _return = out;
                break;
            }
            loop {
                cond = 0u32;
                if cond {
                    continue;
                } else {
                    break;
                }
            }
            return;
        }
        ");
    }

    #[test]
    fn formats_short_circuit_as_an_if() {
        let left = local("left");
        let out = local("out");
        let body = body(
            "logical",
            vec![(left.clone(), Type::BOOL)],
            vec![(out.clone(), Type::BOOL)],
            Type::BOOL,
            local("_ret"),
            // `left && right` after lowering: the right side only runs when the left side
            // did not already decide the answer.
            vec![
                assign(
                    Place::local(out.clone()),
                    Rvalue::Place(operand(Place::local(left))),
                ),
                Statement::If {
                    condition: operand(Place::local(out.clone())),
                    then_block: block(
                        vec![assign(
                            Place::local(out),
                            Rvalue::Literal(syn::Lit::Bool(syn::LitBool::new(
                                true,
                                Span::call_site(),
                            ))),
                        )],
                        vec![],
                    ),
                    else_block: None,
                },
            ],
            vec![],
        );
        insta::assert_snapshot!(body.display(), @"
        fn logical(left: bool) -> bool {
            let out: bool;
            let _return: bool;

            out = left;
            if out {
                out = true;
            }
        }
        ");
    }

    #[test]
    fn disambiguates_shadowed_names() {
        let outer = local("x");
        let inner = local("x");
        // A local the program already calls `x_1`: the generated suffixes must step over it.
        let collides = local("x_1");
        let body = body(
            "shadow",
            vec![],
            vec![
                (outer.clone(), Type::U32),
                (inner.clone(), Type::BOOL),
                (collides.clone(), Type::U32),
            ],
            Type::UNIT,
            local("_ret"),
            vec![
                assign(Place::local(outer), int("1u32")),
                assign(Place::local(inner), int("2u32")),
                assign(Place::local(collides), int("3u32")),
            ],
            vec![],
        );
        insta::assert_snapshot!(body.display(), @"
        fn shadow() -> () {
            let x_2: u32;
            let x_3: bool;
            let x_1: u32;
            let _return: ();

            x_2 = 1u32;
            x_3 = 2u32;
            x_1 = 3u32;
        }
        ");
    }

    #[test]
    fn rejects_inference_variables() {
        let x = local("x");
        let mut locals = IndexMap::new();
        locals.insert(x.clone(), Type::Unknown(crate::type_::UnknownType::new(7)));
        let return_place = local("_ret");
        locals.insert(return_place.clone(), Type::UNIT);
        let flags = flags(&locals);
        let error = Body::new_for_test(
            ident("bad"),
            locals,
            vec![],
            return_place,
            Block::empty(Span::call_site()),
            flags,
            Knowns::empty(),
        )
        .expect_err("a body with an inference variable must be rejected");
        assert!(
            error.message().contains("inference variable"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn rejects_places_that_are_not_locals_of_the_body() {
        let stray = local("stray");
        let return_place = local("_ret");
        let mut locals = IndexMap::new();
        locals.insert(return_place.clone(), Type::UNIT);
        let flags = flags(&locals);
        let error = Body::new_for_test(
            ident("bad"),
            locals,
            vec![stray],
            return_place,
            Block::empty(Span::call_site()),
            flags,
            Knowns::empty(),
        )
        .expect_err("an argument that is not a local must be rejected");
        assert!(
            error.message().contains("not among the body's locals"),
            "unexpected error: {error}"
        );
    }
}
