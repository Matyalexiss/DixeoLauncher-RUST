use crate::models::{DEFAULT_RAM_MB, MAX_RAM_MB, MIN_RAM_MB, SystemMemoryInfo};
use sysinfo::System;

pub fn detect_total_system_ram_mb() -> u64 {
    let mut sys = System::new();
    sys.refresh_memory();
    let total_bytes = sys.total_memory();
    if total_bytes > 0 {
        total_bytes / (1024 * 1024)
    } else {
        8192
    }
}

pub fn compute_safe_max_ram_mb(total_mb: u64) -> u32 {
    let reserve_mb = (total_mb / 4).max(2048);
    let safe_mb = total_mb.saturating_sub(reserve_mb).max(MIN_RAM_MB as u64);
    let clamped = safe_mb.min(MAX_RAM_MB as u64) as u32;
    ((clamped / 512) * 512).max(MIN_RAM_MB)
}

pub fn get_system_memory_info() -> SystemMemoryInfo {
    let total_mb = detect_total_system_ram_mb();
    let safe_max_mb = compute_safe_max_ram_mb(total_mb);
    let recommended_mb = safe_max_mb.min(DEFAULT_RAM_MB);
    SystemMemoryInfo {
        total_mb,
        safe_max_mb,
        recommended_mb,
    }
}

pub fn analyze_crash_reason(log_text: &str) -> String {
    if log_text.trim().is_empty() {
        return "Minecraft se detuvo inesperadamente antes de completar el inicio.".to_string();
    }
    let lower = log_text.to_ascii_lowercase();
    if lower.contains("could not reserve enough space") || lower.contains("outofmemoryerror") {
        "Memoria RAM insuficiente o demasiado alta para tu PC: ajusta la RAM asignada en Configuración (ej. 3.0 o 4.0 GB).".to_string()
    } else if lower.contains("noclassdeffounderror") || lower.contains("classnotfoundexception") {
        "Falta una librería o recurso de Fabric/Minecraft: usa 'Verificar archivos' en Configuración o pulsa JUGAR de nuevo.".to_string()
    } else if lower.contains("glfw error") || lower.contains("pixel format not accelerated") || lower.contains("opengl") {
        "Error gráfico / OpenGL: actualiza los drivers de tu tarjeta de video e intenta nuevamente.".to_string()
    } else if lower.contains("incompatible mod") || lower.contains("modresolutionexception") {
        "Conflicto de mods detectado en la instancia. Usa 'Verificar archivos' en Configuración para restaurar el modpack.".to_string()
    } else if lower.contains("unsupportedclassversionerror") {
        "Versión de Java incompatible: se requiere Java 21 para Minecraft 1.21.4.".to_string()
    } else {
        "Minecraft se cerró inesperadamente al iniciar. Intenta verificar los archivos del modpack desde Configuración.".to_string()
    }
}
