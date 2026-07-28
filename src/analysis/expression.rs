use crate::{
    analysis::{
        Block, Literal, LocalBindingIdent, ParameterDependentConst, ParameterDependentMethod,
        StructOrVariantDefinition, function::FunctionAnalysisContext, pattern::Pattern,
    },
    definitions::{ConstDefinition, FunctionDefinition, StructDefinition},
    type_::Type,
};

pub enum ExpressionKind {
    Array(ArrayExpression),
    Assign(AssignExpression),
    Block(BlockExpression),
    Break(BreakExpression),
    Call(CallExpression),
    Cast(CastExpression),
    Continue(syn::ExprContinue),
    StructFieldAccess(StructFieldAccessExpression),
    TupleFieldAccess(TupleFieldAccessExpression),
    ForLoop(ForLoopExpression),
    Loop(LoopExpression),
    If(IfExpression),
    Literal(Literal),
    Match(MatchExpression),
    FunctionPointer(FunctionPointerExpression),
    LocalBindingValue(LocalBindingValueExpression),
    UnitStructOrVariantValue(UnitStructOrVariantValueExpression),
    Const(ConstExpression),
    Range(RangeExpression),
    Reference(ReferenceExpression),
    Return(ReturnExpression),
    StructOrVariant(StructOrVariantExpression),
    Tuple(TupleExpression),
    WhileLoop(WhileLoopExpression),
}

// `BinaryExpression`, `UnaryExpression`, `IndexExpression`, `MethodCallExpression`
// should be replaced with `CallExpression` + `FunctionPointerExpression` (as `callable` field).
pub enum IntermediateExpressionKind {
    Resolved(ExpressionKind),
    Binary(BinaryExpression),
    Unary(UnaryExpression),
    Index(IndexExpression),
    MethodCall(MethodCallExpression),
    Unresolved,
}

pub struct Expression {
    pub kind: IntermediateExpressionKind,
    pub syn_repr: syn::Expr,
}

impl Expression {
    pub fn new(syn_repr: syn::Expr) -> Self {
        Self {
            kind: IntermediateExpressionKind::Unresolved,
            syn_repr,
        }
    }

    pub fn resolve(&mut self, context: &mut FunctionAnalysisContext<'_>) -> anyhow::Result<()> {
        todo!()
    }
}

pub struct ArrayExpression {
    pub elements: Vec<Expression>,
    pub syn_repr: syn::ExprArray,
}

pub struct TupleExpression {
    pub elements: Vec<Expression>,
    pub syn_repr: syn::ExprTuple,
}

pub struct AssignExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub syn_repr: syn::ExprAssign,
}

// Temporary representation, should be replaced with `ResolvedCallExpression`.
pub struct BinaryExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub syn_repr: syn::ExprBinary,
}

// Temporary representation, should be replaced with `ResolvedCallExpression`.
pub struct UnaryExpression {
    pub inner: Box<Expression>,
    pub syn_repr: syn::ExprUnary,
}

// Temporary representation, should be replaced with `ResolvedCallExpression`.
pub struct IndexExpression {
    pub base: Box<Expression>,
    pub index: Box<Expression>,
    pub syn_repr: syn::ExprIndex,
}

// Potentially with a label.
pub struct BlockExpression {
    // from syn_repr: label
    pub block: Block,
    pub syn_repr: SynExprBlock,
}

pub enum SynExprBlock {
    Block(syn::ExprBlock),
    Const(syn::ExprConst),
    Unsafe(syn::ExprUnsafe),
}

pub struct BreakExpression {
    pub value: Option<Box<Expression>>,
    pub syn_repr: syn::ExprBreak,
}

pub struct ReturnExpression {
    pub value: Option<Box<Expression>>,
    pub syn_repr: syn::ExprReturn,
}

pub enum SynExprCall {
    Call(syn::ExprCall),
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(syn::ExprUnary),
    Index(syn::ExprIndex),
}

pub struct CallExpression {
    pub callable: Box<Expression>,
    pub args: Vec<Expression>,
    pub syn_repr: SynExprCall,
}

pub struct CastExpression {
    pub inner: Box<Expression>,
    pub destination_type: Type,
    pub syn_repr: syn::ExprCast,
}

pub struct StructFieldAccessExpression {
    // from syn_repr: member
    pub struct_definition: StructDefinition,
    pub base: Box<Expression>,
    pub syn_repr: syn::ExprField,
}

pub struct TupleFieldAccessExpression {
    // from syn_repr: member
    pub struct_definition: StructDefinition,
    pub base: Box<Expression>,
    pub syn_repr: syn::ExprField,
}

pub struct ForLoopExpression {
    pub pattern: Pattern,
    pub iterator: Box<Expression>,
    pub block: Block,
    pub syn_repr: syn::ExprForLoop,
}

pub struct LoopExpression {
    pub block: Block,
    pub syn_repr: syn::ExprLoop,
}

pub struct WhileLoopExpression {
    pub condition: Box<Expression>,
    pub body: Block,
    pub syn_repr: syn::ExprWhile,
}

pub struct IfExpression {
    pub condition: Box<Expression>,
    pub then: Box<Block>,
    pub else_: Box<Expression>,
    pub syn_repr: syn::ExprIf,
}

pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Box<Expression>>,
    pub body: Box<Expression>,
    pub syn_repr: syn::Arm,
}

pub struct MatchExpression {
    pub base: Box<Expression>,
    pub arms: Vec<MatchArm>,
    pub syn_repr: syn::ExprMatch,
}

// Temporary representation, should be replaced with `ResolvedCallExpression`.
pub struct MethodCallExpression {
    pub receiver: Box<Expression>,
    pub generic_arguments: Vec<Type>,
    pub arguments: Vec<Expression>,
    pub syn_repr: syn::ExprMethodCall,
}

pub enum SynMethodCall {
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(syn::ExprUnary),
    Index(syn::ExprIndex),
}

pub enum FunctionPointerExpressionKind {
    // Functions, methods (both inherent and trait impls),
    // tuple struct/variant constructors
    Function(FunctionDefinition),
    // Trait impl method on a type that is not yet substituted.
    ParameterDependent(ParameterDependentMethod),
}

pub struct LocalBindingValueExpression {
    pub binding_ident: LocalBindingIdent,
    pub syn_repr: syn::Path,
}

pub enum SynExprFunctionPointer {
    Path(syn::Path),
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(syn::ExprUnary),
    Index(syn::ExprIndex),
}

pub struct FunctionPointerExpression {
    pub kind: FunctionPointerExpressionKind,
    pub syn_item: SynExprFunctionPointer,
}

pub struct UnitStructOrVariantValueExpression {
    pub definition: StructOrVariantDefinition,
    pub syn_repr: syn::Path,
}

pub enum ConstKind {
    Resolved(ConstDefinition),
    ParameterDependent(ParameterDependentConst),
}

pub struct ConstExpression {
    pub kind: ConstKind,
    pub syn_repr: syn::Path,
}

pub struct RangeExpression {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    pub syn_repr: syn::ExprRange,
}

pub struct ReferenceExpression {
    // from syn_repr: mutability
    pub inner: Box<Expression>,
    pub syn_repr: syn::ExprRange,
}

pub struct FieldValue {
    pub value: Box<Expression>,
    pub syn_repr: syn::FieldValue,
}

pub struct StructOrVariantExpression {
    pub definition: StructOrVariantDefinition,
    pub fields: Vec<FieldValue>,
    pub rest: Option<Box<Expression>>,
    pub syn_repr: syn::ExprStruct,
}
