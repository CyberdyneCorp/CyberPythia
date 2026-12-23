//! The tools, grouped by topic.

mod code;
mod context;
mod memory;
mod reports;
mod repositories;
mod work_items;

use super::tool::Tool;

pub fn all() -> Vec<Tool> {
    let mut tools = repositories::tools();
    tools.extend(work_items::tools());
    tools.extend(context::tools());
    tools.extend(code::tools());
    tools.extend(reports::tools());
    tools.extend(memory::tools());
    tools
}
