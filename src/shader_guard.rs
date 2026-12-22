//! Bounded WGSL material snippet validator and last-known-good store.
//!
//! User materials in Atomic are standalone WGSL snippets defining optional pure helper functions
//! (and `const` / `struct` definitions) plus one required entry function:
//!
//! ```wgsl
//! fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32>
//! ```
//!
//! Snippets are parsed and validated with Naga (`wgsl-in`, `Capabilities::empty()`), then checked
//! against structural and cost limits so only fixed-cost math and helper functions pass.

use naga::front::wgsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use naga::{
    AddressSpace, ArraySize, Block, Expression, Function, MathFunction, Module, Scalar, ScalarKind,
    Span, Statement, TypeInner, VectorSize,
};

/// Maximum accepted WGSL snippet size in bytes.
pub const MAX_SOURCE_BYTES: usize = 16 * 1024;
/// Maximum accepted WGSL snippet line count.
pub const MAX_SOURCE_LINES: usize = 512;
/// Maximum delimiter (`(`, `[`, `{`) nesting depth allowed before invoking Naga's parser.
pub const MAX_BRACKET_DEPTH: usize = 32;
/// Maximum number of functions (including `material`) in a snippet.
pub const MAX_FUNCTIONS: usize = 16;
/// Maximum helper call-chain depth starting from `material`.
pub const MAX_CALL_DEPTH: usize = 8;
/// Maximum control-flow nesting depth (`Block`, `If`, `Switch`) inside a function.
pub const MAX_CONTROL_FLOW_DEPTH: usize = 8;
/// Maximum `switch` cases in a single `switch` statement.
pub const MAX_SWITCH_CASES: usize = 16;
/// Maximum local variables in a single function.
pub const MAX_LOCAL_VARS: usize = 32;
/// Maximum IR expressions in a single function.
pub const MAX_EXPRESSIONS_PER_FN: usize = 256;
/// Maximum IR statements across all functions in the module.
pub const MAX_TOTAL_STATEMENTS: usize = 256;
/// Maximum IR expressions across all functions in the module.
pub const MAX_TOTAL_EXPRESSIONS: usize = 512;
/// Maximum distinct types in the module arena.
pub const MAX_TYPES: usize = 64;
/// Maximum module-level `const` declarations.
pub const MAX_CONSTANTS: usize = 64;
/// Maximum global constant expressions.
pub const MAX_GLOBAL_EXPRESSIONS: usize = 256;
/// Maximum elements in any fixed-size array type.
pub const MAX_ARRAY_LEN: u32 = 64;
/// Maximum members in any `struct` type.
pub const MAX_STRUCT_MEMBERS: usize = 16;
/// Maximum bytes of any single type, counting everything nested inside it.
pub const MAX_TYPE_BYTES: u32 = 4 * 1024;
/// Maximum bytes of all local variables in one function.
pub const MAX_LOCAL_BYTES: u32 = 16 * 1024;
/// Maximum expanded worst-case work units for `material` (accounting for helper call fan-out).
pub const MAX_EXPANDED_COST: u32 = 1024;

/// Retains the most recent WGSL material snippet that passed [`validate`].
///
/// When a candidate replacement fails validation, the previously validated source is preserved.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastGood {
    source: Option<String>,
}

#[cfg(test)]
impl LastGood {
    /// Creates an empty store with no validated source yet.
    pub const fn new() -> Self {
        Self { source: None }
    }

    /// Validates `source` and creates a store initialized with it.
    pub fn from_valid(source: impl Into<String>) -> Result<Self, String> {
        let source = source.into();
        validate(&source)?;
        Ok(Self {
            source: Some(source),
        })
    }

    /// Validates `candidate` and replaces the stored source only if validation succeeds.
    ///
    /// On error, the previously stored source (if any) remains untouched.
    pub fn try_update(&mut self, candidate: impl Into<String>) -> Result<(), String> {
        let candidate = candidate.into();
        validate(&candidate)?;
        self.source = Some(candidate);
        Ok(())
    }

    /// Returns the last validated WGSL source, if one has been stored.
    pub fn current(&self) -> Option<&str> {
        self.source.as_deref()
    }
}

/// Validates a user WGSL material snippet.
///
/// Returns `Ok(())` only if `source` parses and validates cleanly under Naga with no extensions,
/// defines `fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32>`,
/// contains no entry points, globals, resource bindings, loops, texture reads, barriers, or
/// side-effecting/stage-specific operations, and stays within all structural and cost limits.
pub fn validate(source: &str) -> Result<(), String> {
    check_source_bounds(source)?;

    let module = wgsl::parse_str(source).map_err(|err| format_parse_error(source, &err))?;

    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
    validator
        .validate(&module)
        .map_err(|err| format_validation_error(source, &err))?;

    check_module_structure(source, &module)?;
    check_types(source, &module)?;
    check_functions_and_cost(source, &module)?;

    Ok(())
}

fn check_source_bounds(source: &str) -> Result<(), String> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(format!(
            "material snippet is {} bytes (limit {MAX_SOURCE_BYTES})",
            source.len()
        ));
    }
    if source.trim().is_empty() {
        return Err("material snippet is empty".to_string());
    }
    if source.as_bytes().contains(&0) {
        return Err("material snippet contains a NUL byte".to_string());
    }

    let mut line: u32 = 1;
    let mut col: u32 = 1;
    let mut depth: usize = 0;
    let mut block_comment_depth: u32 = 0;
    let mut in_line_comment = false;

    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            col = 1;
            in_line_comment = false;
            if line as usize > MAX_SOURCE_LINES {
                return Err(format!(
                    "line {line}:1: material snippet exceeds {MAX_SOURCE_LINES} lines"
                ));
            }
            i += 1;
            continue;
        }

        if in_line_comment {
            col += 1;
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < bytes.len() {
            if block_comment_depth == 0 && bytes[i + 1] == b'/' {
                in_line_comment = true;
                col += 2;
                i += 2;
                continue;
            }
            if bytes[i + 1] == b'*' {
                block_comment_depth += 1;
                col += 2;
                i += 2;
                continue;
            }
        }

        if block_comment_depth > 0 {
            if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                block_comment_depth -= 1;
                col += 2;
                i += 2;
            } else {
                col += 1;
                i += 1;
            }
            continue;
        }

        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                if depth > MAX_BRACKET_DEPTH {
                    return Err(format!(
                        "line {line}:{col}: delimiter nesting depth exceeds limit {MAX_BRACKET_DEPTH}"
                    ));
                }
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }

        col += 1;
        i += 1;
    }

    Ok(())
}

fn check_module_structure(source: &str, module: &Module) -> Result<(), String> {
    if let Some(ep) = module.entry_points.first() {
        return Err(format!(
            "entry points are not allowed in material snippets (found `{}`)",
            ep.name
        ));
    }

    if let Some((handle, gv)) = module.global_variables.iter().next() {
        let span = module.global_variables.get_span(handle);
        let name = gv.name.as_deref().unwrap_or("<unnamed>");
        return Err(format_span_error(
            source,
            span,
            format!("global variables and resource bindings are not allowed (found `{name}`)"),
        ));
    }

    if let Some((handle, ov)) = module.overrides.iter().next() {
        let span = module.overrides.get_span(handle);
        let name = ov.name.as_deref().unwrap_or("<unnamed>");
        return Err(format_span_error(
            source,
            span,
            format!("`override` declarations are not allowed (found `{name}`)"),
        ));
    }

    if module.functions.len() > MAX_FUNCTIONS {
        return Err(format!(
            "snippet defines {} functions (limit {MAX_FUNCTIONS})",
            module.functions.len()
        ));
    }
    if module.types.len() > MAX_TYPES {
        return Err(format!(
            "snippet defines {} types (limit {MAX_TYPES})",
            module.types.len()
        ));
    }
    if module.constants.len() > MAX_CONSTANTS {
        return Err(format!(
            "snippet defines {} constants (limit {MAX_CONSTANTS})",
            module.constants.len()
        ));
    }
    if module.global_expressions.len() > MAX_GLOBAL_EXPRESSIONS {
        return Err(format!(
            "snippet has {} global expressions (limit {MAX_GLOBAL_EXPRESSIONS})",
            module.global_expressions.len()
        ));
    }

    Ok(())
}

fn check_types(source: &str, module: &Module) -> Result<(), String> {
    for (handle, ty) in module.types.iter() {
        let span = module.types.get_span(handle);
        let bytes = ty.inner.try_size(module.to_ctx());
        if !bytes.is_some_and(|b| b <= MAX_TYPE_BYTES) {
            return Err(format_span_error(
                source,
                span,
                format!("type is too large (limit {MAX_TYPE_BYTES} bytes, counting everything inside it)"),
            ));
        }
        match &ty.inner {
            TypeInner::Scalar(s) => check_scalar(source, span, *s)?,
            TypeInner::Vector { scalar, .. } => check_scalar(source, span, *scalar)?,
            TypeInner::Matrix { scalar, .. } => {
                if *scalar != Scalar::F32 {
                    return Err(format_span_error(
                        source,
                        span,
                        "only `f32` matrices are allowed in material snippets",
                    ));
                }
            }
            TypeInner::Array { size, .. } => match size {
                ArraySize::Constant(len) if len.get() <= MAX_ARRAY_LEN => {}
                ArraySize::Constant(len) => {
                    return Err(format_span_error(
                        source,
                        span,
                        format!("array length {} exceeds limit {MAX_ARRAY_LEN}", len.get()),
                    ));
                }
                ArraySize::Dynamic | ArraySize::Pending(_) => {
                    return Err(format_span_error(
                        source,
                        span,
                        "dynamic and override-sized arrays are not allowed in material snippets",
                    ));
                }
            },
            TypeInner::Struct { members, .. } => {
                if members.len() > MAX_STRUCT_MEMBERS {
                    return Err(format_span_error(
                        source,
                        span,
                        format!(
                            "struct has {} members (limit {MAX_STRUCT_MEMBERS})",
                            members.len()
                        ),
                    ));
                }
                for member in members {
                    if member.binding.is_some() {
                        return Err(format_span_error(
                            source,
                            span,
                            "stage I/O attributes (`@location`/`@builtin`) are not allowed on struct members",
                        ));
                    }
                }
            }
            TypeInner::Pointer { space, .. } | TypeInner::ValuePointer { space, .. } => {
                if *space != AddressSpace::Function {
                    return Err(format_span_error(
                        source,
                        span,
                        "non-local pointer address spaces are not allowed in material snippets",
                    ));
                }
            }
            TypeInner::Image { .. } | TypeInner::Sampler { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "texture and sampler types are not allowed in material snippets",
                ));
            }
            TypeInner::Atomic(_) => {
                return Err(format_span_error(
                    source,
                    span,
                    "atomic types are not allowed in material snippets",
                ));
            }
            TypeInner::AccelerationStructure { .. } | TypeInner::RayQuery { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "ray tracing types are not allowed in material snippets",
                ));
            }
            TypeInner::BindingArray { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "binding arrays are not allowed in material snippets",
                ));
            }
            TypeInner::CooperativeMatrix { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "cooperative matrix types are not allowed in material snippets",
                ));
            }
        }
    }
    Ok(())
}

fn check_scalar(source: &str, span: Span, scalar: Scalar) -> Result<(), String> {
    let allowed = matches!(
        (scalar.kind, scalar.width),
        (ScalarKind::Float, 4)
            | (ScalarKind::Sint, 4)
            | (ScalarKind::Uint, 4)
            | (ScalarKind::Bool, 1)
    );
    if !allowed {
        return Err(format_span_error(
            source,
            span,
            "only `f32`, `i32`, `u32`, and `bool` scalar types are allowed in material snippets",
        ));
    }
    Ok(())
}

fn check_functions_and_cost(source: &str, module: &Module) -> Result<(), String> {
    let mut total_statements: usize = 0;
    let mut total_expressions: usize = 0;
    // Indexed by `Handle<Function>::index()`: `(expanded_work_units, max_call_depth)`.
    // Naga validates that callees precede callers in `module.functions` (DAG, no recursion).
    let mut fn_stats: Vec<(u32, usize)> = vec![(0, 0); module.functions.len()];
    let mut material_handle = None;

    for (handle, func) in module.functions.iter() {
        let fn_span = module.functions.get_span(handle);
        let fn_name = func.name.as_deref().unwrap_or("<unnamed>");

        if func.local_variables.len() > MAX_LOCAL_VARS {
            return Err(format_span_error(
                source,
                fn_span,
                format!(
                    "function `{fn_name}` defines {} local variables (limit {MAX_LOCAL_VARS})",
                    func.local_variables.len()
                ),
            ));
        }

        if func.expressions.len() > MAX_EXPRESSIONS_PER_FN {
            return Err(format_span_error(
                source,
                fn_span,
                format!(
                    "function `{fn_name}` has {} expressions (limit {MAX_EXPRESSIONS_PER_FN})",
                    func.expressions.len()
                ),
            ));
        }

        // Every type is at most MAX_TYPE_BYTES by now, so this sum cannot overflow.
        let local_bytes: u32 = func
            .local_variables
            .iter()
            .map(|(_, local)| module.types[local.ty].inner.size(module.to_ctx()))
            .sum();
        if local_bytes > MAX_LOCAL_BYTES {
            return Err(format_span_error(
                source,
                fn_span,
                format!("function `{fn_name}` keeps {local_bytes} bytes of local variables (limit {MAX_LOCAL_BYTES})"),
            ));
        }

        total_expressions += func.expressions.len();
        if total_expressions > MAX_TOTAL_EXPRESSIONS {
            return Err(format_span_error(
                source,
                fn_span,
                format!(
                    "snippet has {total_expressions} total expressions (limit {MAX_TOTAL_EXPRESSIONS})"
                ),
            ));
        }

        check_function_interface(source, module, func, fn_span, fn_name)?;
        if fn_name == "material" {
            if material_handle.is_some() {
                return Err(format_span_error(
                    source,
                    fn_span,
                    "duplicate `material` function definition",
                ));
            }
            check_material_signature(source, module, func, fn_span)?;
            material_handle = Some(handle);
        }

        let expr_work = check_expressions(source, func)?;
        let mut block_state = BlockWalkState {
            callee_stats: &fn_stats,
            total_statements: &mut total_statements,
            work: expr_work,
            max_call_depth: 0,
        };
        check_block(source, &func.body, 0, &mut block_state)?;

        if block_state.work > MAX_EXPANDED_COST {
            return Err(format_span_error(
                source,
                fn_span,
                format!(
                    "function `{fn_name}` estimated cost {} exceeds limit {MAX_EXPANDED_COST}",
                    block_state.work
                ),
            ));
        }

        fn_stats[handle.index()] = (block_state.work, block_state.max_call_depth);
    }

    if material_handle.is_none() {
        return Err(
            "missing required function `fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32>`"
                .to_string(),
        );
    }

    Ok(())
}

fn check_function_interface(
    source: &str,
    module: &Module,
    func: &Function,
    fn_span: Span,
    fn_name: &str,
) -> Result<(), String> {
    for arg in &func.arguments {
        if arg.binding.is_some() {
            return Err(format_span_error(
                source,
                fn_span,
                format!(
                    "stage I/O attributes (`@location`/`@builtin`) are not allowed on parameters of `{fn_name}`"
                ),
            ));
        }
        if matches!(
            module.types[arg.ty].inner,
            TypeInner::Pointer { .. } | TypeInner::ValuePointer { .. }
        ) {
            return Err(format_span_error(
                source,
                fn_span,
                format!(
                    "pointer parameters are not allowed in `{fn_name}` (helpers must be pure value functions)"
                ),
            ));
        }
    }

    if let Some(res) = &func.result
        && res.binding.is_some()
    {
        return Err(format_span_error(
            source,
            fn_span,
            format!(
                "stage I/O attributes (`@location`/`@builtin`) are not allowed on the return value of `{fn_name}`"
            ),
        ));
    }

    Ok(())
}

fn check_material_signature(
    source: &str,
    module: &Module,
    func: &Function,
    fn_span: Span,
) -> Result<(), String> {
    const EXPECTED: &str =
        "fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32>";

    if func.arguments.len() != 4 {
        return Err(format_span_error(
            source,
            fn_span,
            format!(
                "`material` must take 4 parameters (found {}); expected `{EXPECTED}`",
                func.arguments.len()
            ),
        ));
    }

    let expected_args = [
        (
            "uv",
            TypeInner::Vector {
                size: VectorSize::Bi,
                scalar: Scalar::F32,
            },
            "vec2<f32>",
        ),
        (
            "normal",
            TypeInner::Vector {
                size: VectorSize::Tri,
                scalar: Scalar::F32,
            },
            "vec3<f32>",
        ),
        (
            "color",
            TypeInner::Vector {
                size: VectorSize::Tri,
                scalar: Scalar::F32,
            },
            "vec3<f32>",
        ),
        ("time", TypeInner::Scalar(Scalar::F32), "f32"),
    ];

    for (idx, (param_label, expected_inner, type_name)) in expected_args.iter().enumerate() {
        let actual = &module.types[func.arguments[idx].ty].inner;
        if actual != expected_inner {
            return Err(format_span_error(
                source,
                fn_span,
                format!(
                    "`material` parameter {} (`{param_label}`) must have type `{type_name}`; expected `{EXPECTED}`",
                    idx + 1
                ),
            ));
        }
    }

    let expected_ret = TypeInner::Vector {
        size: VectorSize::Tri,
        scalar: Scalar::F32,
    };
    let ret_ok = func
        .result
        .as_ref()
        .is_some_and(|res| module.types[res.ty].inner == expected_ret);
    if !ret_ok {
        return Err(format_span_error(
            source,
            fn_span,
            format!("`material` must return `vec3<f32>`; expected `{EXPECTED}`"),
        ));
    }

    Ok(())
}

fn check_expressions(source: &str, func: &Function) -> Result<u32, String> {
    let mut work: u32 = 0;
    for (handle, expr) in func.expressions.iter() {
        let span = func.expressions.get_span(handle);
        match expr {
            Expression::Literal(_)
            | Expression::Constant(_)
            | Expression::ZeroValue(_)
            | Expression::Compose { .. }
            | Expression::Access { .. }
            | Expression::AccessIndex { .. }
            | Expression::Splat { .. }
            | Expression::Swizzle { .. }
            | Expression::FunctionArgument(_)
            | Expression::LocalVariable(_)
            | Expression::Load { .. }
            | Expression::Unary { .. }
            | Expression::Binary { .. }
            | Expression::Select { .. }
            | Expression::Relational { .. }
            | Expression::As { .. }
            | Expression::CallResult(_) => {
                work = work.saturating_add(1);
            }
            Expression::Math { fun, .. } => {
                work = work.saturating_add(math_work_units(*fun));
            }
            Expression::GlobalVariable(_) => {
                return Err(format_span_error(
                    source,
                    span,
                    "global variables are not allowed in material snippets",
                ));
            }
            Expression::Override(_) => {
                return Err(format_span_error(
                    source,
                    span,
                    "override constants are not allowed in material snippets",
                ));
            }
            Expression::ImageSample { .. }
            | Expression::ImageLoad { .. }
            | Expression::ImageQuery { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "texture reads and queries are not allowed in material snippets",
                ));
            }
            Expression::Derivative { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "derivative operations (`dpdx`/`dpdy`/`fwidth`) are not allowed in material snippets",
                ));
            }
            Expression::AtomicResult { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "atomic operations are not allowed in material snippets",
                ));
            }
            Expression::WorkGroupUniformLoadResult { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "workgroup operations are not allowed in material snippets",
                ));
            }
            Expression::ArrayLength(_) => {
                return Err(format_span_error(
                    source,
                    span,
                    "runtime array length queries are not allowed in material snippets",
                ));
            }
            Expression::RayQueryVertexPositions { .. }
            | Expression::RayQueryProceedResult
            | Expression::RayQueryGetIntersection { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "ray tracing operations are not allowed in material snippets",
                ));
            }
            Expression::SubgroupBallotResult | Expression::SubgroupOperationResult { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "subgroup operations are not allowed in material snippets",
                ));
            }
            Expression::CooperativeLoad { .. } | Expression::CooperativeMultiplyAdd { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "cooperative matrix operations are not allowed in material snippets",
                ));
            }
        }
    }
    Ok(work)
}

fn math_work_units(fun: MathFunction) -> u32 {
    match fun {
        MathFunction::Sin
        | MathFunction::Cos
        | MathFunction::Tan
        | MathFunction::Sinh
        | MathFunction::Cosh
        | MathFunction::Tanh
        | MathFunction::Asin
        | MathFunction::Acos
        | MathFunction::Atan
        | MathFunction::Atan2
        | MathFunction::Asinh
        | MathFunction::Acosh
        | MathFunction::Atanh
        | MathFunction::Exp
        | MathFunction::Exp2
        | MathFunction::Log
        | MathFunction::Log2
        | MathFunction::Pow
        | MathFunction::Sqrt
        | MathFunction::InverseSqrt
        | MathFunction::Length
        | MathFunction::Distance
        | MathFunction::Normalize
        | MathFunction::SmoothStep
        | MathFunction::Reflect
        | MathFunction::Refract
        | MathFunction::Inverse
        | MathFunction::Determinant => 4,
        _ => 1,
    }
}

struct BlockWalkState<'a> {
    callee_stats: &'a [(u32, usize)],
    total_statements: &'a mut usize,
    work: u32,
    max_call_depth: usize,
}

fn check_block(
    source: &str,
    block: &Block,
    depth: usize,
    state: &mut BlockWalkState<'_>,
) -> Result<(), String> {
    if depth > MAX_CONTROL_FLOW_DEPTH {
        let span = block
            .span_iter()
            .next()
            .map(|(_, s)| *s)
            .unwrap_or(Span::UNDEFINED);
        return Err(format_span_error(
            source,
            span,
            format!("control-flow nesting depth exceeds limit {MAX_CONTROL_FLOW_DEPTH}"),
        ));
    }

    for (stmt, &span) in block.span_iter() {
        *state.total_statements += 1;
        if *state.total_statements > MAX_TOTAL_STATEMENTS {
            return Err(format_span_error(
                source,
                span,
                format!("snippet exceeds {MAX_TOTAL_STATEMENTS} total statements"),
            ));
        }

        match stmt {
            Statement::Emit(_) => {}
            Statement::Block(inner) => {
                check_block(source, inner, depth + 1, state)?;
            }
            Statement::If { accept, reject, .. } => {
                state.work = state.work.saturating_add(1);
                check_block(source, accept, depth + 1, state)?;
                check_block(source, reject, depth + 1, state)?;
            }
            Statement::Switch { cases, .. } => {
                if cases.len() > MAX_SWITCH_CASES {
                    return Err(format_span_error(
                        source,
                        span,
                        format!(
                            "switch has {} cases (limit {MAX_SWITCH_CASES})",
                            cases.len()
                        ),
                    ));
                }
                state.work = state.work.saturating_add(1);
                for case in cases {
                    check_block(source, &case.body, depth + 1, state)?;
                }
            }
            Statement::Break | Statement::Return { .. } => {}
            Statement::Store { .. } => {
                state.work = state.work.saturating_add(1);
            }
            Statement::Call {
                function: callee, ..
            } => {
                let (callee_work, callee_depth) = state.callee_stats[callee.index()];
                let call_depth = callee_depth.saturating_add(1);
                if call_depth > MAX_CALL_DEPTH {
                    return Err(format_span_error(
                        source,
                        span,
                        format!("helper call depth {call_depth} exceeds limit {MAX_CALL_DEPTH}"),
                    ));
                }
                state.max_call_depth = state.max_call_depth.max(call_depth);
                state.work = state.work.saturating_add(1).saturating_add(callee_work);
            }
            Statement::Loop { .. } | Statement::Continue => {
                return Err(format_span_error(
                    source,
                    span,
                    "loops are not allowed in material snippets (fixed-cost math only)",
                ));
            }
            Statement::Kill => {
                return Err(format_span_error(
                    source,
                    span,
                    "`discard` is not allowed in material snippets",
                ));
            }
            Statement::ControlBarrier(_)
            | Statement::MemoryBarrier(_)
            | Statement::WorkGroupUniformLoad { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "barriers and workgroup operations are not allowed in material snippets",
                ));
            }
            Statement::ImageStore { .. } | Statement::ImageAtomic { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "texture writes are not allowed in material snippets",
                ));
            }
            Statement::Atomic { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "atomic operations are not allowed in material snippets",
                ));
            }
            Statement::RayQuery { .. } | Statement::RayPipelineFunction(_) => {
                return Err(format_span_error(
                    source,
                    span,
                    "ray tracing operations are not allowed in material snippets",
                ));
            }
            Statement::SubgroupBallot { .. }
            | Statement::SubgroupGather { .. }
            | Statement::SubgroupCollectiveOperation { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "subgroup operations are not allowed in material snippets",
                ));
            }
            Statement::CooperativeStore { .. } => {
                return Err(format_span_error(
                    source,
                    span,
                    "cooperative matrix operations are not allowed in material snippets",
                ));
            }
        }
    }

    Ok(())
}

fn format_parse_error(source: &str, err: &wgsl::ParseError) -> String {
    if let Some(loc) = err.location(source) {
        format!(
            "line {}:{}: parse error: {}",
            loc.line_number,
            loc.line_position,
            err.message()
        )
    } else {
        format!("parse error: {}", err.message())
    }
}

fn format_validation_error(
    source: &str,
    err: &naga::WithSpan<naga::valid::ValidationError>,
) -> String {
    if let Some(loc) = err.location(source) {
        format!(
            "line {}:{}: validation error: {err}",
            loc.line_number, loc.line_position
        )
    } else {
        format!("validation error: {err}")
    }
}

fn format_span_error(source: &str, span: Span, msg: impl std::fmt::Display) -> String {
    if let Some(range) = span.to_range()
        && range.end <= source.len()
        && source.is_char_boundary(range.start)
    {
        let loc = span.location(source);
        format!("line {}:{}: {msg}", loc.line_number, loc.line_position)
    } else {
        msg.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const VALID_SIMPLE: &str = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    let pulse = 0.5 + 0.5 * sin(time + uv.x * 6.2831853);
    let ndl = max(dot(normalize(normal), vec3<f32>(0.0, 0.0, 1.0)), 0.0);
    return clamp(color * (0.35 + 0.65 * ndl) * (0.8 + 0.2 * pulse), vec3<f32>(0.0), vec3<f32>(1.0));
}
"#;

    const VALID_WITH_HELPERS: &str = r#"
const TAU: f32 = 6.2831853;

struct RimConfig {
    power: f32,
    strength: f32,
}

fn fresnel(normal: vec3<f32>, cfg: RimConfig) -> f32 {
    let ndv = clamp(dot(normalize(normal), vec3<f32>(0.0, 0.0, 1.0)), 0.0, 1.0);
    return pow(1.0 - ndv, cfg.power) * cfg.strength;
}

fn palette(t: f32) -> vec3<f32> {
    let a = vec3<f32>(0.5, 0.5, 0.5);
    let b = vec3<f32>(0.5, 0.5, 0.5);
    let c = vec3<f32>(1.0, 1.0, 1.0);
    let d = vec3<f32>(0.0, 0.33, 0.67);
    return a + b * cos(TAU * (c * t + d));
}

fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    let cfg = RimConfig(3.0, 0.45);
    let rim = fresnel(normal, cfg);
    let wave = smoothstep(0.0, 1.0, 0.5 + 0.5 * sin(uv.x * TAU + time));
    let accent = palette(uv.y * 0.5 + time * 0.1);
    var out = mix(color, accent, wave * 0.25) + vec3<f32>(rim);
    if (uv.y < 0.0) {
        out = color;
    }
    return clamp(out, vec3<f32>(0.0), vec3<f32>(1.0));
}
"#;

    #[test]
    fn accepts_valid_snippets() {
        assert_eq!(validate(VALID_SIMPLE), Ok(()));
        assert_eq!(validate(VALID_WITH_HELPERS), Ok(()));
    }

    #[test]
    fn rejects_huge_nested_types_and_locals() {
        let material = |types: &str, body: &str| {
            format!(
                "{types}\nfn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {{\n{body}\nreturn color;\n}}"
            )
        };
        // 256 MiB per pixel, although each level is within the length limit.
        let nested = "var x: array<array<array<array<vec4<f32>, 64>, 64>, 64>, 64>; x[0][0][0][0] = vec4<f32>(time);";
        // Past what fits in 32 bits.
        let deeper = "var x: array<array<array<array<array<array<vec4<f32>, 64>, 64>, 64>, 64>, 64>, 64>; x[0][0][0][0][0][0] = vec4<f32>(time);";
        let in_struct = "var b: B; b.a[0].v[0] = vec4<f32>(time);";
        let structs = "struct A { v: array<vec4<f32>, 64>, w: array<vec4<f32>, 64> }\nstruct B { a: array<A, 64> }";
        for source in [material("", nested), material("", deeper), material(structs, in_struct)] {
            assert!(validate(&source).is_err(), "{source}");
        }
        let many: String = (0..20).map(|i| format!("var v{i}: array<vec4<f32>, 64>; v{i}[0] = vec4<f32>(time);\n")).collect();
        let err = validate(&material("", &many)).unwrap_err();
        assert!(err.contains("local variables"), "{err}");
        // One plain array of the longest allowed length still works.
        let plain = "var x: array<vec4<f32>, 64>; x[0] = vec4<f32>(time);";
        assert_eq!(validate(&material("", plain)), Ok(()));
    }

    #[test]
    fn rejects_missing_or_invalid_material_signature() {
        let missing = "fn helper(x: f32) -> f32 { return x * 2.0; }";
        let err = validate(missing).unwrap_err();
        assert!(err.contains("missing required function"), "{err}");

        let wrong_arity = r#"
fn material(uv: vec2<f32>, color: vec3<f32>) -> vec3<f32> {
    return color + vec3<f32>(uv, 0.0);
}
"#;
        let err = validate(wrong_arity).unwrap_err();
        assert!(err.contains("4 parameters"), "{err}");
        assert!(err.contains("line 2:"), "{err}");

        let wrong_param = r#"
fn material(uv: vec3<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    return color + normal + uv * time;
}
"#;
        let err = validate(wrong_param).unwrap_err();
        assert!(err.contains("parameter 1"), "{err}");

        let wrong_return = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec4<f32> {
    return vec4<f32>(color + normal + vec3<f32>(uv, time), 1.0);
}
"#;
        let err = validate(wrong_return).unwrap_err();
        assert!(err.contains("must return `vec3<f32>`"), "{err}");

        let with_binding = r#"
fn material(@location(0) uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    return color + normal + vec3<f32>(uv, time);
}
"#;
        let err = validate(with_binding).unwrap_err();
        assert!(
            err.contains("validation error") || err.contains("stage I/O"),
            "{err}"
        );
    }

    #[test]
    fn rejects_loops() {
        let for_loop = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    var acc = color;
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        acc = acc + normal * 0.01;
    }
    return acc + vec3<f32>(uv, time) * 0.0;
}
"#;
        let err = validate(for_loop).unwrap_err();
        assert!(err.contains("loops are not allowed"), "{err}");
        assert!(err.contains("line 4:"), "{err}");

        let while_loop = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    var i: u32 = 0u;
    while (i < 2u) {
        i = i + 1u;
    }
    return color + normal * 0.0 + vec3<f32>(uv, time) * 0.0;
}
"#;
        let err = validate(while_loop).unwrap_err();
        assert!(err.contains("loops are not allowed"), "{err}");

        let raw_loop = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    loop {
        break;
    }
    return color + normal * 0.0 + vec3<f32>(uv, time) * 0.0;
}
"#;
        let err = validate(raw_loop).unwrap_err();
        assert!(err.contains("loops are not allowed"), "{err}");
    }

    #[test]
    fn rejects_globals_bindings_stage_code_and_side_effects() {
        let entry_point = r#"
@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    return color;
}
"#;
        let err = validate(entry_point).unwrap_err();
        assert!(err.contains("entry points are not allowed"), "{err}");

        let texture_global = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    return color;
}
"#;
        let err = validate(texture_global).unwrap_err();
        assert!(err.contains("global variables"), "{err}");
        assert!(err.contains("line 2:"), "{err}");

        let private_global = r#"
var<private> state: f32 = 0.0;
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    state = time;
    return color;
}
"#;
        let err = validate(private_global).unwrap_err();
        assert!(err.contains("global variables"), "{err}");

        let discard_stmt = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    if (uv.x < 0.0) {
        discard;
    }
    return color;
}
"#;
        let err = validate(discard_stmt).unwrap_err();
        assert!(err.contains("`discard` is not allowed"), "{err}");
        assert!(err.contains("line 4:"), "{err}");

        let derivative = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    let d = dpdx(uv.x);
    return color + vec3<f32>(d);
}
"#;
        let err = validate(derivative).unwrap_err();
        assert!(err.contains("derivative"), "{err}");
        assert!(err.contains("line 3:"), "{err}");

        let barrier = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    workgroupBarrier();
    return color;
}
"#;
        let err = validate(barrier).unwrap_err();
        assert!(err.contains("barriers"), "{err}");

        let ptr_param = r#"
fn mutate(x: ptr<function, f32>) {
    *x = 1.0;
}
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    var v = time;
    mutate(&v);
    return color * v;
}
"#;
        let err = validate(ptr_param).unwrap_err();
        assert!(err.contains("pointer parameters are not allowed"), "{err}");
    }

    #[test]
    fn rejects_excessive_cost_and_bounds() {
        let huge = " ".repeat(MAX_SOURCE_BYTES + 1);
        assert!(validate(&huge).unwrap_err().contains("bytes"));

        let deep_parens = format!(
            "fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {{ return {}color{}; }}",
            "(".repeat(MAX_BRACKET_DEPTH + 2),
            ")".repeat(MAX_BRACKET_DEPTH + 2)
        );
        let err = validate(&deep_parens).unwrap_err();
        assert!(err.contains("nesting depth"), "{err}");

        let big_array = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    var buf: array<f32, 256>;
    buf[0] = time;
    return color + vec3<f32>(buf[0]);
}
"#;
        let err = validate(big_array).unwrap_err();
        assert!(err.contains("array length"), "{err}");

        // Exponential helper call fan-out: 4^4 = 256 calls to h0 exceeds MAX_EXPANDED_COST.
        let call_blowup = r#"
fn h0(x: vec3<f32>) -> vec3<f32> {
    return sin(x) * 0.5 + vec3<f32>(0.5);
}
fn h1(x: vec3<f32>) -> vec3<f32> {
    return h0(x) + h0(x) + h0(x) + h0(x);
}
fn h2(x: vec3<f32>) -> vec3<f32> {
    return h1(x) + h1(x) + h1(x) + h1(x);
}
fn h3(x: vec3<f32>) -> vec3<f32> {
    return h2(x) + h2(x) + h2(x) + h2(x);
}
fn h4(x: vec3<f32>) -> vec3<f32> {
    return h3(x) + h3(x) + h3(x) + h3(x);
}
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    return h4(color + normal + vec3<f32>(uv, time));
}
"#;
        let err = validate(call_blowup).unwrap_err();
        assert!(err.contains("estimated cost"), "{err}");

        let syntax_err = "fn material(uv: vec2<f32>) -> {\n";
        let err = validate(syntax_err).unwrap_err();
        assert!(err.contains("line 1:"), "{err}");
    }

    #[test]
    fn last_good_preserves_previous_valid_source_on_invalid_update() {
        let mut store = LastGood::new();
        assert_eq!(store.current(), None);

        assert!(store.try_update("not valid wgsl").is_err());
        assert_eq!(store.current(), None);

        store
            .try_update(VALID_SIMPLE)
            .expect("valid snippet should store");
        assert_eq!(store.current(), Some(VALID_SIMPLE));

        let bad_replacement = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    loop { break; }
    return color;
}
"#;
        let err = store.try_update(bad_replacement).unwrap_err();
        assert!(err.contains("loops are not allowed"), "{err}");
        assert_eq!(
            store.current(),
            Some(VALID_SIMPLE),
            "failed update must preserve last-known-good source"
        );

        store
            .try_update(VALID_WITH_HELPERS)
            .expect("second valid snippet should replace first");
        assert_eq!(store.current(), Some(VALID_WITH_HELPERS));

        assert!(LastGood::from_valid(bad_replacement).is_err());
        let init = LastGood::from_valid(VALID_SIMPLE).expect("from_valid should accept valid");
        assert_eq!(init.current(), Some(VALID_SIMPLE));
    }

    #[test]
    #[ignore = "microbenchmark; run with `cargo test --release shader_guard::tests::bench_validate_representative_snippet -- --ignored --nocapture`"]
    fn bench_validate_representative_snippet() {
        // Warm up once before timing.
        validate(VALID_WITH_HELPERS).expect("representative snippet must validate");

        const ITERATIONS: u32 = 200;
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            validate(VALID_WITH_HELPERS).expect("representative snippet must validate");
        }
        let elapsed = start.elapsed();
        let avg = elapsed / ITERATIONS;
        eprintln!(
            "shader_guard::validate representative snippet: {ITERATIONS} iters in {:?} (avg {:?}/call)",
            elapsed, avg
        );
        assert!(
            avg < Duration::from_millis(3),
            "expected average validation time under 3ms, got {:?}",
            avg
        );
    }
}
