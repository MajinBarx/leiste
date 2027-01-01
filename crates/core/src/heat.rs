//! How hot the processor is. Windows tells only drivers, so this reads what the MCP plugin of FanControl says about its sensors.
use serde_json::Value;

/// Degrees Celsius out of the answer to `list_temperatures`. Sensors are called as in LibreHardwareMonitor: `/amdcpu/0/temperature/2`.
pub fn processor(answer: &str) -> Option<f32> {
    let v: Value = serde_json::from_str(answer).ok()?;
    let inner: Value = serde_json::from_str(v.pointer("/result/content/0/text")?.as_str()?).ok()?;
    let text = |s: &Value, k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_lowercase();
    let found: Vec<(String, f32)> = inner
        .get("temperatures")?
        .as_array()?
        .iter()
        .filter(|s| text(s, "id").split('/').nth(1).is_some_and(|p| p.ends_with("cpu")))
        .filter_map(|s| Some((text(s, "originalName"), s.get("value")?.as_f64()? as f32)))
        .filter(|(name, t)| !name.contains("distance") && (1.0..150.0).contains(t))
        .collect();
    // The whole processor, or else its hottest part.
    let whole = found.iter().find(|(name, _)| name.contains("tctl") || name.contains("package")).map(|f| f.1);
    whole.or_else(|| found.iter().map(|f| f.1).reduce(f32::max))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn answer(sensors: &[(&str, &str, f64)]) -> String {
        let list: Vec<_> = sensors.iter().map(|(id, name, t)| serde_json::json!({ "id": id, "name": "mine", "originalName": name, "value": t })).collect();
        serde_json::json!({ "result": { "content": [{ "type": "text", "text": serde_json::json!({ "temperatures": list }).to_string() }] } }).to_string()
    }
    #[test]
    fn finds_the_processor_among_the_sensors() {
        let gpu = ("NVApiWrapper/0-AD103-A/sensor/0", "GPU", 90.0);
        let board = ("/lpc/nct6701d/temperature/1", "Temperature #1", 46.0);
        assert_eq!(processor(&answer(&[gpu, board, ("/amdcpu/0/temperature/11", "CCD1 (Tdie)", 70.0), ("/amdcpu/0/temperature/2", "Core (Tctl/Tdie)", 67.5)])), Some(67.5));
        let core = ("/intelcpu/0/temperature/0", "CPU Core #1", 50.0);
        assert_eq!(processor(&answer(&[core, ("/intelcpu/0/temperature/9", "CPU Core #1 Distance to TjMax", 60.0), ("/intelcpu/0/temperature/1", "CPU Core #2", 55.0)])), Some(55.0));
        // A sensor that says nothing, no processor, and answers of another kind.
        for a in [answer(&[("/amdcpu/0/temperature/2", "Core (Tctl/Tdie)", 0.0), gpu]), answer(&[gpu, board]), String::new(), r#"{"error":{"code":-1}}"#.into()] {
            assert_eq!(processor(&a), None, "{a}");
        }
    }
}
