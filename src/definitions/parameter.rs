//! Generic type parameters.

mod const_;
mod const_expr;

pub use self::const_::{
    ConstParameter, ConstParameterValue, UnknownConstParamValue, evaluate_const_param_expr,
    evaluate_const_param_expr_from_syn_type, unwrap_const_arg_expr,
};

use {
    crate::{
        Context, ScopePath, bail,
        definitions::{Knowns, bounds::Bounds},
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        infer::erase_regions,
        packages::Definitions,
        path_resolver::PathContext,
        type_::{
            LifetimeParameter, Region, RegionSlot, Type, TypeParameter, TypeParseContext,
            syn_type_to_type,
        },
        type_check::UnknownFactory,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        borrow::Cow,
        fmt::{self, Display, Formatter},
        iter::once,
    },
    syn::{Ident, spanned::Spanned},
    tracing::error,
};

/// A generic parameter of an item: `'a`, `T` or `const N: usize`.
///
/// Wherever the parameters of one item are listed, the lifetime parameters come first: they
/// cannot be declared anywhere else. A trait's implicit `Self` is the exception, which
/// comes before them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum Parameter {
    Lifetime(LifetimeParameter),
    Type(TypeParameter),
    Const(ConstParameter),
}

/// How many of `params` are lifetime parameters.
pub fn lifetime_param_count(params: &[Parameter]) -> usize {
    params
        .iter()
        .filter(|param| param.as_lifetime().is_some())
        .count()
}

impl Parameter {
    pub fn ident(&self) -> &Ident {
        match self {
            Parameter::Lifetime(param) => param.ident(),
            Parameter::Type(param) => param.ident(),
            Parameter::Const(param) => param.ident(),
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            Parameter::Lifetime(param) => format!("lifetime parameter `'{}`", param.ident()),
            Parameter::Type(param) => param.description_for_error(),
            Parameter::Const(param) => param.description_for_error(),
        }
    }

    /// Names the parameter's kind for diagnostics that name the ident separately.
    pub fn kind_for_error(&self) -> &'static str {
        match self {
            Parameter::Lifetime(_) => "lifetime parameter",
            Parameter::Type(_) => "type parameter",
            Parameter::Const(_) => "const parameter",
        }
    }

    pub fn as_lifetime(&self) -> Option<&LifetimeParameter> {
        if let Self::Lifetime(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_type(&self) -> Option<&TypeParameter> {
        if let Self::Type(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_const(&self) -> Option<&ConstParameter> {
        if let Self::Const(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn to_value(&self) -> ParameterValue {
        match self.clone() {
            Parameter::Lifetime(param) => ParameterValue::region(Region::Param(param)),
            Parameter::Type(param) => ParameterValue::Type(param.into()),
            Parameter::Const(param) => ParameterValue::Const(param.into()),
        }
    }

    /// A value for the parameter that is yet to be found out. Nothing finds out a lifetime
    /// before the borrow checker, so that one is erased.
    pub fn unknown_value(&self, unknown_factory: &mut UnknownFactory) -> ParameterValue {
        match self {
            Parameter::Lifetime(_) => ParameterValue::region(Region::Erased),
            Parameter::Type(_) => {
                ParameterValue::Type(unknown_factory.create_unknown_type().into())
            }
            Parameter::Const(_) => {
                ParameterValue::Const(unknown_factory.create_unknown_const().into())
            }
        }
    }

    #[allow(dead_code)]
    pub fn declaration_scope_path(&self) -> &ScopePath {
        match self {
            Parameter::Lifetime(param) => param.declaration_scope_path(),
            Parameter::Type(param) => param.declaration_scope_path(),
            Parameter::Const(param) => param.declaration_scope_path(),
        }
    }

    pub fn has_default(&self) -> bool {
        match self {
            Parameter::Lifetime(_) => false,
            Parameter::Type(param) => param.default().is_some(),
            Parameter::Const(param) => param.default().is_some(),
        }
    }

    pub fn default_span(&self) -> Option<Cow<'_, Span>> {
        match self {
            Parameter::Lifetime(_) => None,
            Parameter::Type(param) => param.default().map(|d| d.span()),
            Parameter::Const(param) => param.default().map(|d| d.span()),
        }
    }

    /// Parse the default the parameter is declared with, under the bounds of its
    /// declaration. It is kept in the [`Parameters`] of the definition that declares the
    /// parameter: see [`Parameters::with_defaults`].
    fn parse_default(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<ParameterValue> {
        match self {
            Parameter::Lifetime(_) => {
                bail!(ErrorLevel::Detailed, "a lifetime parameter has no default")
            }
            Parameter::Type(param) => {
                let type_ = syn_type_to_type(
                    context,
                    param.declaration_scope_path(),
                    param
                        .default()
                        .context(ErrorLevel::Detailed, "missing expected default")?,
                    PathContext::Regular,
                    knowns,
                    &mut TypeParseContext::default(),
                    error_level,
                )?;
                Ok(type_.into())
            }
            Parameter::Const(param) => {
                let type_ = param.parse_type(context, knowns, error_level)?;
                let expr = param
                    .default()
                    .context(ErrorLevel::Detailed, "missing expected default")?;
                evaluate_const_param_expr(
                    context,
                    param.declaration_scope_path(),
                    expr,
                    &type_,
                    knowns,
                    error_level,
                )
                .map(Into::into)
            }
        }
    }

    /// Whether the parameter is declared `#[may_dangle]`.
    pub fn may_dangle(&self) -> bool {
        match self {
            Parameter::Lifetime(parameter) => parameter.may_dangle(),
            Parameter::Type(parameter) => parameter.may_dangle(),
            Parameter::Const(_) => false,
        }
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn is_type(&self) -> bool {
        matches!(self, Self::Type(..))
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn is_const(&self) -> bool {
        matches!(self, Self::Const(..))
    }

    #[must_use]
    pub fn is_lifetime(&self) -> bool {
        matches!(self, Self::Lifetime(..))
    }
}

/// What a [`Parameter`] stands for in one use of the item that declares it.
///
/// A list of these has one value for each parameter of the item, in the order the
/// parameters are declared. A lifetime that is not written is there as
/// [`Region::Erased`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum ParameterValue {
    /// A lifetime argument. It takes no part in comparing or hashing: see [`RegionSlot`].
    Region(RegionSlot),
    Type(Type),
    Const(ConstParameterValue),
}

/// Generic arguments as they are shown in angle brackets: `<A, B>`. Lifetimes are left
/// out, and so are the brackets if nothing else is there.
pub struct DisplayValues<'a>(pub &'a [ParameterValue]);

impl Display for DisplayValues<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut shown = self.0.iter().filter(|value| value.as_region().is_none());
        let Some(first) = shown.next() else {
            return Ok(());
        };
        write!(f, "<{first}")?;
        for value in shown {
            write!(f, ", {value}")?;
        }
        write!(f, ">")
    }
}

impl Display for ParameterValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            ParameterValue::Region(region) => write!(f, "{}", region.region()),
            ParameterValue::Type(type_) => write!(f, "{type_}"),
            ParameterValue::Const(value) => write!(f, "{value}"),
        }
    }
}

impl ParameterValue {
    pub fn region(region: Region) -> Self {
        Self::Region(RegionSlot::new(region))
    }

    pub fn has_params(&self) -> bool {
        match self {
            ParameterValue::Region(_) => false,
            ParameterValue::Type(type_) => type_.has_params(),
            ParameterValue::Const(value) => {
                value.is_param() || value.is_infer() || value.is_unknown()
            }
        }
    }

    pub fn has_unknowns(&self) -> bool {
        match self {
            ParameterValue::Region(_) => false,
            ParameterValue::Type(type_) => type_.has_unknowns(),
            ParameterValue::Const(value) => value.has_unknowns(),
        }
    }

    pub fn is_param(&self, param: &Parameter) -> bool {
        match self {
            ParameterValue::Region(region) => match region.region() {
                Region::Param(self_param) => Some(self_param) == param.as_lifetime(),
                _ => false,
            },
            ParameterValue::Type(type_) => match type_ {
                Type::Parameter(self_param) => Some(self_param) == param.as_type(),
                _ => false,
            },
            ParameterValue::Const(value) => match value {
                ConstParameterValue::Integer(_)
                | ConstParameterValue::Bool(_)
                | ConstParameterValue::Char(_)
                | ConstParameterValue::Infer
                | ConstParameterValue::Unknown(_) => false,
                ConstParameterValue::Param(self_param) => Some(self_param) == param.as_const(),
            },
        }
    }

    pub fn is_infer(&self) -> bool {
        match self {
            ParameterValue::Region(_) => false,
            ParameterValue::Type(type_) => type_.is_infer(),
            ParameterValue::Const(value) => value.is_infer(),
        }
    }

    pub fn to_param(&self) -> Option<Parameter> {
        match self {
            ParameterValue::Region(region) => match region.region() {
                Region::Param(self_param) => Some(Parameter::Lifetime(self_param.clone())),
                _ => None,
            },
            ParameterValue::Type(type_) => match type_ {
                Type::Parameter(self_param) => Some(Parameter::Type(self_param.clone())),
                _ => None,
            },
            ParameterValue::Const(value) => match value {
                ConstParameterValue::Integer(_)
                | ConstParameterValue::Bool(_)
                | ConstParameterValue::Char(_)
                | ConstParameterValue::Infer
                | ConstParameterValue::Unknown(_) => None,
                ConstParameterValue::Param(self_param) => {
                    Some(Parameter::Const(self_param.clone()))
                }
            },
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let value = match self {
            ParameterValue::Region(region) => {
                ParameterValue::region(context.mapping.substitute_region(region.region()))
            }
            ParameterValue::Type(type_) => ParameterValue::Type(type_.substitute_params(context)?),
            ParameterValue::Const(value) => {
                ParameterValue::Const(value.substitute_params(context.mapping))
            }
        };
        Ok(value)
    }

    pub fn as_region(&self) -> Option<&Region> {
        if let Self::Region(v) = self {
            Some(v.region())
        } else {
            None
        }
    }

    pub fn as_type(&self) -> Option<&Type> {
        if let Self::Type(v) = self {
            Some(v)
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub fn as_const(&self) -> Option<&ConstParameterValue> {
        if let Self::Const(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

/// Type parameters, their values and bounds on them.
///
/// When type substitution happens, values and bounds of all parameters
/// are adjusted accordingly. Parameters themselves never change.
///
/// Note that values often contain other type parameters. They're not guaranteed
/// to be concrete.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parameters {
    params: Vec<Parameter>,
    /// params and values have the same length.
    values: Vec<ParameterValue>,
    bounds: Bounds,
    /// The default each parameter is declared with, if it is declared with one, in terms
    /// of the parameters themselves. As long as `params`, or empty for parameters that are
    /// not those of a definition which can declare defaults.
    defaults: Vec<Option<ParameterValue>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParamMapping {
    types: IndexMap<Type, Type>,
    consts: IndexMap<ConstParameterValue, ConstParameterValue>,
    regions: IndexMap<LifetimeParameter, Region>,
}

impl ParamMapping {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_param_pairs(pairs: impl IntoIterator<Item = (Parameter, ParameterValue)>) -> Self {
        let mut output = Self::default();
        for (param, value) in pairs {
            output.insert_param_mapping(param, value);
        }

        output
    }

    pub fn from_type_pairs(pairs: impl IntoIterator<Item = (Type, Type)>) -> Self {
        Self {
            types: pairs.into_iter().collect(),
            ..Self::default()
        }
    }

    pub fn from_type_pair(from: Type, to: Type) -> Self {
        Self::from_type_pairs(once((from, to)))
    }

    // TODO: skip equivalent mappings
    pub fn insert_param_mapping(&mut self, param: Parameter, value: ParameterValue) {
        match (param, value) {
            (Parameter::Type(param), ParameterValue::Type(value)) => {
                self.types.insert(param.into(), value);
            }
            (Parameter::Const(param), ParameterValue::Const(value)) => {
                self.consts.insert(param.into(), value);
            }
            (Parameter::Lifetime(param), ParameterValue::Region(value)) => {
                self.regions.insert(param, value.region().clone());
            }
            (Parameter::Lifetime(_), ParameterValue::Type(_) | ParameterValue::Const(_))
            | (Parameter::Type(_), ParameterValue::Region(_) | ParameterValue::Const(_))
            | (Parameter::Const(_), ParameterValue::Region(_) | ParameterValue::Type(_)) => {
                error!("ParamMapping: param kind mismatch");
            }
        }
    }

    /// What `region` stands for: what a lifetime parameter is mapped to, and `region`
    /// itself if it is anything else.
    pub fn substitute_region(&self, region: &Region) -> Region {
        if let Region::Param(param) = region
            && let Some(mapped) = self.regions.get(param)
        {
            return mapped.clone();
        }
        region.clone()
    }

    pub fn insert_type_mapping(&mut self, from: Type, to: Type) {
        self.types.insert(from, to);
    }

    pub fn insert_const_mapping(&mut self, from: ConstParameterValue, to: ConstParameterValue) {
        self.consts.insert(from, to);
    }

    #[allow(dead_code)]
    pub fn from_const_pairs(
        pairs: impl IntoIterator<Item = (ConstParameterValue, ConstParameterValue)>,
    ) -> Self {
        Self {
            consts: pairs.into_iter().collect(),
            ..Self::default()
        }
    }

    #[allow(dead_code)]
    pub fn from_const_pair(from: ConstParameterValue, to: ConstParameterValue) -> Self {
        Self::from_const_pairs(once((from, to)))
    }

    /// The mapping that does what applying `self` and then `later` does.
    ///
    /// What `self` maps is mapped to the same thing with `later` applied to it. What it
    /// leaves alone is still a parameter afterwards, so `later` gets to map it.
    pub fn then(&self, later: SubstitutionContext<'_>) -> Result<Self> {
        let mut output = ParamMapping::new();
        for (from, to) in &self.types {
            output.insert_type_mapping(from.clone(), to.substitute_params(later)?);
        }
        for (from, to) in &self.consts {
            output.insert_const_mapping(from.clone(), to.substitute_params(later.mapping));
        }
        for (from, to) in &self.regions {
            output
                .regions
                .insert(from.clone(), later.mapping.substitute_region(to));
        }
        for (from, to) in &later.mapping.types {
            if !output.types.contains_key(from) {
                output.insert_type_mapping(from.clone(), to.clone());
            }
        }
        for (from, to) in &later.mapping.consts {
            if !output.consts.contains_key(from) {
                output.insert_const_mapping(from.clone(), to.clone());
            }
        }
        for (from, to) in &later.mapping.regions {
            if !output.regions.contains_key(from) {
                output.regions.insert(from.clone(), to.clone());
            }
        }
        Ok(output)
    }

    pub fn add_from(&mut self, other: ParamMapping) {
        self.types.extend(other.types);
        self.consts.extend(other.consts);
        self.regions.extend(other.regions);
    }

    /// The same mapping, with the lifetimes in what it maps to erased.
    pub fn without_regions(&self) -> Self {
        Self {
            types: self
                .types
                .iter()
                .map(|(from, to)| (from.clone(), erase_regions(to)))
                .collect(),
            consts: self.consts.clone(),
            regions: self
                .regions
                .keys()
                .map(|from| (from.clone(), Region::Erased))
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.consts.is_empty() && self.regions.is_empty()
    }

    pub fn types(&self) -> &IndexMap<Type, Type> {
        &self.types
    }

    pub fn regions(&self) -> &IndexMap<LifetimeParameter, Region> {
        &self.regions
    }

    pub fn insert_region_mapping(&mut self, from: LifetimeParameter, to: Region) {
        self.regions.insert(from, to);
    }

    #[allow(dead_code)]
    pub fn consts(&self) -> &IndexMap<ConstParameterValue, ConstParameterValue> {
        &self.consts
    }

    pub fn has_param(&self, param: &Parameter) -> bool {
        match param {
            Parameter::Lifetime(param) => self.regions.contains_key(param),
            Parameter::Type(param) => self.types.contains_key(&Type::Parameter(param.clone())),
            Parameter::Const(param) => self
                .consts
                .contains_key(&ConstParameterValue::Param(param.clone())),
        }
    }

    #[allow(dead_code)]
    pub fn inverse(&self) -> ParamMapping {
        ParamMapping {
            types: self
                .types
                .iter()
                .map(|(a, b)| (b.clone(), a.clone()))
                .collect(),
            consts: self
                .consts
                .iter()
                .map(|(a, b)| (b.clone(), a.clone()))
                .collect(),
            // Only a lifetime parameter can be mapped back from.
            regions: self
                .regions
                .iter()
                .filter_map(|(a, b)| match b {
                    Region::Param(b) => Some((b.clone(), Region::Param(a.clone()))),
                    _ => None,
                })
                .collect(),
        }
    }

    #[allow(dead_code)]
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let mut output = ParamMapping::new();
        for (from, to) in &self.types {
            output.insert_type_mapping(
                from.substitute_params(context)?,
                to.substitute_params(context)?,
            );
        }
        for (from, to) in &self.consts {
            output.insert_const_mapping(
                from.substitute_params(context.mapping),
                to.substitute_params(context.mapping),
            );
        }
        for (from, to) in &self.regions {
            output
                .regions
                .insert(from.clone(), context.mapping.substitute_region(to));
        }
        Ok(output)
    }
}

/// Everything `substitute_params` needs: the definitions to resolve against, the parameter
/// mapping to apply, the bounds already known to hold, and the error level.
#[derive(Debug, Clone, Copy)]
pub struct SubstitutionContext<'a> {
    pub definitions: Definitions<'a>,
    pub mapping: &'a ParamMapping,
    /// Bounds already known to hold on the type parameters here: the substituted bounds
    /// of every enclosing item.
    pub knowns: &'a Knowns,
    pub error_level: ErrorLevel,
}

impl<'a> SubstitutionContext<'a> {
    pub fn new(
        definitions: Definitions<'a>,
        mapping: &'a ParamMapping,
        knowns: &'a Knowns,
        error_level: ErrorLevel,
    ) -> Self {
        Self {
            definitions,
            mapping,
            knowns,
            error_level,
        }
    }

    /// The same context, with the new knowns.
    pub fn with_knowns<'b>(self, knowns: &'b Knowns) -> SubstitutionContext<'b>
    where
        'a: 'b,
    {
        SubstitutionContext { knowns, ..self }
    }
}

impl Parameters {
    pub fn empty() -> Self {
        Self::new_without_defaults(Vec::new(), Bounds::empty())
    }

    /// Create a new set of parameters with unset values.
    pub fn new_without_defaults(params: Vec<Parameter>, bounds: Bounds) -> Self {
        Self {
            values: params.iter().map(|param| param.to_value()).collect(),
            params,
            bounds,
            defaults: Vec::new(),
        }
    }

    /// The parameters that a struct, an enum, a union, a type alias or a trait declares
    /// in `scope_path`, with the bounds on them and the defaults they are declared with.
    ///
    /// They are made once for a declaration, and its definition is made with them. That
    /// they are there before the rest of the definition is what lets a declaration name
    /// itself and leave a default out, as in `struct Tree<T = u8> { children: Vec<Tree> }`.
    pub fn parse_with_defaults(
        context: Definitions<'_>,
        scope_path: &ScopePath,
        params: &[Parameter],
        error_level: ErrorLevel,
    ) -> Result<Self> {
        context
            .package_caches(scope_path.package_id())?
            .parameters
            .get_or_compute(
                scope_path,
                || {
                    Error::new_spanless(
                        ErrorId::CyclicDefinition,
                        format!(
                            "cannot resolve generic parameters of `{scope_path}` because they \
                             depend on themselves"
                        ),
                        error_level,
                    )
                },
                || {
                    // No prior knowledge: these declarations inherit no bounds.
                    let bounds = context.scope_bounds(scope_path, &Knowns::EMPTY, error_level)?;
                    Self::parse_with_defaults_inner(context, params.to_vec(), bounds, error_level)
                },
            )
    }

    /// [`Self::new`], with each default parsed under the bounds.
    fn parse_with_defaults_inner(
        context: Definitions<'_>,
        params: Vec<Parameter>,
        bounds: Bounds,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut output = Self::new_without_defaults(params, bounds);
        if output.params.iter().any(Parameter::has_default) {
            let knowns = output.bounds.clone().into_knowns();
            let defaults = output.params.iter().map(|param| {
                if !param.has_default() {
                    return Ok(None);
                }
                let default = param.parse_default(context, &knowns, error_level);
                default
                    .map(Some)
                    .or_err_span(&param.default_span().unwrap())
            });
            output.defaults = defaults.collect::<Result<_>>()?;
        }
        Ok(output)
    }

    /// The same parameters, with the lifetimes in their values erased.
    pub fn without_regions(&self) -> Self {
        let mut output = self.clone();
        for (param, value) in self.params.iter().zip(&mut output.values) {
            match value {
                ParameterValue::Type(type_) => *type_ = erase_regions(type_),
                ParameterValue::Region(_) => {
                    if !value.is_param(param) {
                        *value = ParameterValue::region(Region::Erased);
                    }
                }
                ParameterValue::Const(_) => {}
            }
        }
        output
    }

    /// The default `param` is declared with, if it is one of these parameters and has
    /// one.
    pub fn default_of(&self, param: &Parameter) -> Option<&ParameterValue> {
        let position = self.params.iter().position(|known| known == param)?;
        self.defaults.get(position)?.as_ref()
    }

    /// Returns first parameter that has unset value or a value containing a type parameter.
    pub fn first_unset_param(&self) -> Option<&Parameter> {
        if self.params.len() != self.values.len() {
            return self.params.first();
        }
        self.params
            .iter()
            .zip(&self.values)
            .find(|(_, v)| v.has_params())
            .map(|(p, _)| p)
    }

    /// Returns an error if there are any parameters that are not set to concrete types.
    pub fn ensure_all_set(&self, error_level: ErrorLevel) -> Result<()> {
        if let Some(unset_param) = self.first_unset_param() {
            bail!(
                Error::new_spanless_with_secondary(
                    ErrorId::CannotInferType,
                    "type annotation needed",
                    format!("cannot infer {}", unset_param.description_for_error()),
                    error_level,
                )
                .with_detail(
                    unset_param.ident(),
                    format!("{} defined here", unset_param.kind_for_error()),
                )
            );
        }
        Ok(())
    }

    pub fn params(&self) -> &[Parameter] {
        &self.params
    }

    pub fn values(&self) -> &[ParameterValue] {
        &self.values
    }

    pub fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    pub fn append_bounds(&mut self, other: &Bounds) {
        self.bounds.append(other);
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let bounds = self.bounds.substitute_params(context)?;
        let knowns = bounds.clone().into_knowns().with(context.knowns.clone());
        let context = context.with_knowns(&knowns);
        let mut values = Vec::new();
        for (i, param) in self.params.iter().enumerate() {
            let mapped = match param {
                Parameter::Lifetime(param) => context
                    .mapping
                    .regions
                    .get(param)
                    .cloned()
                    .map(ParameterValue::region),
                Parameter::Type(param) => context
                    .mapping
                    .types
                    .get(&Type::Parameter(param.clone()))
                    .cloned()
                    .map(ParameterValue::Type),
                Parameter::Const(param) => context
                    .mapping
                    .consts
                    .get(&ConstParameterValue::Param(param.clone()))
                    .cloned()
                    .map(ParameterValue::Const),
            };
            let value = if let Some(mapped) = mapped {
                mapped
            } else {
                self.values[i].substitute_params(context)?
            };
            values.push(value);
        }
        Ok(Self {
            params: self.params.clone(),
            values,
            bounds,
            defaults: self.defaults.clone(),
        })
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&Parameter, &ParameterValue)> {
        self.params.iter().zip(&self.values)
    }

    pub fn set_params(&self) -> impl Iterator<Item = (&Parameter, &ParameterValue)> {
        self.params
            .iter()
            .zip(&self.values)
            .filter(|(a, b)| !b.is_param(a))
    }

    /// Whether [`Self::current_mapping`] would produce anything.
    pub fn has_set_params(&self) -> bool {
        self.set_params().next().is_some()
    }

    pub fn current_mapping(&self) -> ParamMapping {
        ParamMapping::from_param_pairs(self.set_params().map(|(a, b)| (a.clone(), b.clone())))
    }

    pub fn create_mapping(&self, new_values: &[ParameterValue]) -> Result<ParamMapping> {
        ensure!(
            self.params.len() == new_values.len(),
            ErrorLevel::Detailed,
            "parameter count mismatch"
        );
        Ok(ParamMapping::from_param_pairs(
            self.params.iter().cloned().zip(new_values.iter().cloned()),
        ))
    }
}
