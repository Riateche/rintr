use {
    crate::{
        ScopePath, analysis::Block, context::InterpreterContext, definitions::FunctionDefinition,
    },
    anyhow::Context,
};

pub struct FunctionAnalysisContext<'a> {
    pub definition: &'a FunctionDefinition,
    pub interpreter: &'a InterpreterContext,
    pub scope_path: &'a ScopePath,
}

pub fn resolve_function(
    context: &InterpreterContext,
    function: &FunctionDefinition,
) -> anyhow::Result<()> {
    let mut context = FunctionAnalysisContext {
        interpreter: context,
        definition: function,
        scope_path: function.fn_scope_path(),
    };

    let block = function
        .implementation()
        .block()
        .context("function has no body")?;

    let mut block = Block::new(block.clone())?;

    loop {
        if resolve_block(&mut context, &mut block)? {
            return Ok(());
        }
    }
}

fn resolve_block(
    context: &mut FunctionAnalysisContext<'_>,
    block: &mut Block,
) -> anyhow::Result<bool> {
    todo!()
}
