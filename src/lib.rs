//! ZteFlow 库目标：设备客户端、解析、图表、状态模型、菜单与平台能力。
//! 可被集成测试（`tests/`）直接引用；`main.rs` 只负责 GUI 组装。

pub mod chart;
pub mod device;
pub mod hash;
pub mod menu;
pub mod model;
pub mod parse;
pub mod platform;
pub mod tray;
