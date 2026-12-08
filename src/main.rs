//! `kotone-plugin-jev.exe`：基于 MCP 2025-11-25 的 TypeSafe AI Jev System-1 决策引擎插件。

use kotone_plugin_jev::bridge;
use kotone_plugin_jev::client::JevEngine;
use kotone_plugin_jev::state::JevConfig;

const HELP: &str = "kotone-plugin-jev：Jev 决策引擎插件（MCP 2025-11-25）。
由 MCP 宿主（如 Kotone）经标准输入输出启动。

环境变量（独立运行时可选）：
  JEV_BASE_URL          服务基础地址（默认 https://api.typesafe.ai）
  JEV_MODEL             模型名称（默认 jev-latest）
  JEV_TIMEOUT_MS        请求超时毫秒数（1000..=30000，默认 8000）
  JEV_PERSONA_FALLBACK  兜底人设提示
  JEV_TEST_API_KEY      仅用于本地冒烟测试的临时接口口令（当凭据库未配置时作为回退）";

#[tokio::main]
async fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--version" | "-V") => {
            println!("{} {}", bridge::NAME, bridge::VERSION);
            return;
        }
        Some("--help" | "-h") => {
            println!("{HELP}");
            return;
        }
        Some(other) => {
            eprintln!("不认识的参数：{other}\n\n{HELP}");
            std::process::exit(2);
        }
        None => {}
    }

    let engine = JevEngine::new(JevConfig::from_env());
    if let Err(err) = bridge::serve_stdio(engine).await {
        eprintln!("MCP 服务运行失败：{err}");
        std::process::exit(1);
    }
}
