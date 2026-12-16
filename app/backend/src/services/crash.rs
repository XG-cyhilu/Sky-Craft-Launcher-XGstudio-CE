//! 崩溃分析：退出码 + 日志关键字。

use std::path::Path;

use super::types::LogLine;

#[derive(Clone, Copy)]
struct Pattern {
    needle: &'static str,
    title: &'static str,
    detail: &'static str,
    suggestion: &'static str,
}

const PATTERNS: &[Pattern] = &[
    Pattern {
        needle: "OutOfMemoryError",
        title: "内存不足",
        detail: "游戏在运行中耗尽了分配的堆内存。",
        suggestion: "在设置里调大最大内存（大型整合包建议 6GB 以上），并关闭占用内存的程序。",
    },
    Pattern {
        needle: "UnsupportedClassVersionError",
        title: "Java 版本过低",
        detail: "当前 Java 版本无法运行该游戏版本。",
        suggestion: "在设置中换用与游戏版本匹配的 Java（1.18+ 用 17，1.20.5+ 用 21）。",
    },
    Pattern {
        needle: "java.lang.ClassNotFoundException",
        title: "缺少依赖库",
        detail: "启动所需的类没有找到，通常是版本文件不完整。",
        suggestion: "删除该版本后重新安装，或检查网络/镜像是否可用。",
    },
    Pattern {
        needle: "NoClassDefFoundError",
        title: "缺少依赖库",
        detail: "启动所需的类没有找到，通常是版本文件不完整或 Mod 缺少前置。",
        suggestion: "重新安装该版本，并确认 Mod 的前置依赖都已安装。",
    },
    Pattern {
        needle: "Could not find or load main class",
        title: "主类缺失",
        detail: "启动命令中的主类不存在，版本 JSON 可能损坏。",
        suggestion: "重新安装该版本。",
    },
    Pattern {
        needle: "Duplicate mods",
        title: "Mod 重复",
        detail: "同一个 Mod 存在多个版本。",
        suggestion: "在版本管理里删掉多余的 Mod 版本。",
    },
    Pattern {
        needle: "Missing or unsupported mandatory dependencies",
        title: "Mod 前置缺失",
        detail: "有 Mod 缺少必需的前置模组。",
        suggestion: "按崩溃日志提示补齐前置 Mod。",
    },
    Pattern {
        needle: "org.spongepowered.asm.mixin",
        title: "Mod 注入失败",
        detail: "Mixin 注入异常，通常是 Mod 与游戏版本不匹配。",
        suggestion: "确认 Mod 支持当前游戏版本，或逐个禁用 Mod 排查。",
    },
    Pattern {
        needle: "GLFW error",
        title: "图形初始化失败",
        detail: "无法创建游戏窗口，常见原因是显卡驱动或远程桌面。",
        suggestion: "更新显卡驱动；远程桌面下建议改用本地环境运行。",
    },
    Pattern {
        needle: "Pixel format not accelerated",
        title: "显卡加速不可用",
        detail: "OpenGL 未启用硬件加速。",
        suggestion: "更新显卡驱动，或在显卡控制面板中为 Java 启用高性能模式。",
    },
    Pattern {
        needle: "A fatal error has been detected by the Java Runtime Environment",
        title: "JVM 崩溃",
        detail: "Java 虚拟机发生致命错误（通常是本地库/驱动问题）。",
        suggestion: "更新显卡驱动与 Java；若使用优化 Mod，尝试先禁用它们。",
    },
    Pattern {
        needle: "java.lang.VerifyError",
        title: "字节码校验失败",
        detail: "某个 Mod 或库与当前 Java 版本不兼容。",
        suggestion: "更换 Java 版本，或更新相关 Mod。",
    },
];

pub fn analyze(code: Option<i32>, logs: &[LogLine], version_id: Option<String>, log_file: Option<String>) -> Option<super::types::CrashReport> {
    if code == Some(0) {
        return None;
    }
    let text = logs
        .iter()
        .rev()
        .take(400)
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    for pattern in PATTERNS {
        if text.contains(pattern.needle) {
            return Some(super::types::CrashReport {
                title: pattern.title.to_string(),
                detail: pattern.detail.to_string(),
                suggestions: vec![pattern.suggestion.to_string()],
                version_id,
                code,
                log_file,
            });
        }
    }

    match code {
        Some(1) => Some(super::types::CrashReport {
            title: "游戏异常退出".into(),
            detail: "游戏以退出码 1 结束，通常是 Mod 冲突或配置错误。".into(),
            suggestions: vec![
                "查看启动日志末尾的报错行".into(),
                "尝试禁用最近添加的 Mod".into(),
            ],
            version_id,
            code,
            log_file,
        }),
        Some(130) => Some(super::types::CrashReport {
            title: "游戏被强制结束".into(),
            detail: "游戏进程收到 SIGINT（退出码 130）。".into(),
            suggestions: vec!["如果不是你手动结束的，检查是否有安全软件拦截".into()],
            version_id,
            code,
            log_file,
        }),
        Some(143) => Some(super::types::CrashReport {
            title: "游戏被终止".into(),
            detail: "游戏进程收到 SIGTERM（退出码 143）。".into(),
            suggestions: vec!["可能被系统或任务管理器结束".into()],
            version_id,
            code,
            log_file,
        }),
        Some(c) if c < 0 => Some(super::types::CrashReport {
            title: "游戏异常退出".into(),
            detail: format!("游戏进程异常结束（代码 {c}）。"),
            suggestions: vec!["查看日志定位原因".into()],
            version_id,
            code,
            log_file,
        }),
        _ => None,
    }
}

pub async fn read_log_tail(path: &str, limit: usize) -> Vec<String> {
    let raw = tokio::fs::read_to_string(Path::new(path)).await.unwrap_or_default();
    let mut lines: Vec<String> = raw.lines().map(|s| s.to_string()).collect();
    if lines.len() > limit {
        lines = lines.split_off(lines.len() - limit);
    }
    lines
}