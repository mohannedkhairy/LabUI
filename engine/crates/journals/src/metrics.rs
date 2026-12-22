//! ISSN-matched journal metrics. Only JCR supplies the policy impact factor.
use anyhow::Result;
use chrono::{Datelike, Utc};
use labui_lab::Paths;
use reqwest::Client;
use serde_json::Value;

pub fn key(cfg: &labui_core::Config) -> String {
    // The independent app has its own opt-in, never the server's credentials.
    if cfg.standalone {
        std::env::var("LABUI_DESKTOP_CLARIVATE_API_KEY").unwrap_or_default()
    } else {
        cfg.setting("JFR_CLARIVATE_API_KEY", "")
    }.trim().to_owned()
}

fn impact_factor(data: &Value, year: i32) -> Option<f64> {
    let hits = data["hits"].as_array()?;
    if hits.len() != 1 || data["metadata"]["total"].as_u64().unwrap_or(1) != 1 {
        return None;
    }
    let hit = &hits[0];
    if !hit["journalCitationReports"].as_array()?.iter().any(|r| r["year"] == year) {
        return None;
    }
    let value = &hit["metrics"]["impactMetrics"]["jif"];
    value.as_f64().or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite() && *v >= 0.)
}

async fn lookup(http: &Client, ids: &[String], key: &str) -> Result<(f64, i32)> {
    let current = Utc::now().year();
    for year in [current - 1, current - 2] {
        for issn in ids {
            let response = http.get("https://api.clarivate.com/apis/wos-journals/v1/journals")
                .header("X-ApiKey", key)
                .query(&[("q", issn.as_str()), ("jcrYear", &year.to_string()), ("jif", "gte:0")])
                .timeout(std::time::Duration::from_secs(12)).send().await?;
            if matches!(response.status().as_u16(), 400 | 404) {
                continue;
            }
            let data = response.error_for_status()?.json::<Value>().await?;
            if let Some(value) = impact_factor(&data, year) {
                return Ok((value, year));
            }
        }
    }
    anyhow::bail!("No unambiguous numeric Journal Impact Factor available in JCR")
}

fn save(paths: &Paths, journal: &Value, value: f64, year: i32) -> Result<bool> {
    anyhow::ensure!(!paths.read_only, "writes disabled");
    let db = labui_lab::open(paths)?;
    let changed = db.execute("UPDATE journal SET impact_factor=?, metadata_json=json_set(metadata_json,'$.jcr_year',?)
        WHERE id=? AND issn_electronic IS ? AND issn_print IS ?
        AND json_extract(metadata_json,'$.active') IS NOT 0 AND impact_factor IS ?
        AND COALESCE(json_extract(metadata_json,'$.jcr_year'),0)<=?",
        rusqlite::params![value, year, journal["id"].as_str(), journal["issn_electronic"].as_str(),
            journal["issn_print"].as_str(), journal["impact_factor"].as_f64(), year])?;
    Ok(changed == 1)
}

pub async fn refresh(http: &Client, paths: &Paths, journal: &Value, ids: &[String], key: &str) -> Result<()> {
    let (value, year) = lookup(http, ids, key).await?;
    anyhow::ensure!(save(paths, journal, value, year)?, "Journal changed or already has a newer report");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use labui_lab::{journal_edit, tracker};
    use serde_json::json;

    #[test]
    fn only_unambiguous_numeric_annual_jif_is_accepted() {
        let mut report = json!({"hits":[{"journalCitationReports":[{"year":2025}],
            "metrics":{"impactMetrics":{"jif":"4.2","jif5Years":7.8}}}]});
        assert_eq!(impact_factor(&report,2025), Some(4.2));
        assert_eq!(impact_factor(&report,2024), None);
        report["metadata"] = json!({"total":2});
        assert_eq!(impact_factor(&report,2025), None);
        report["metadata"] = json!({"total":1});
        for invalid in [json!(true), json!("NaN"), json!(-1), Value::Null, json!("<0.1")] {
            report["hits"][0]["metrics"]["impactMetrics"]["jif"] = invalid;
            assert_eq!(impact_factor(&report,2025), None);
        }
    }

    #[test]
    fn stale_reports_cannot_reverse_an_edit() {
        let dir = std::env::temp_dir().join(format!("labui-if-{}", labui_lab::uuid_hex()));
        let p = Paths { db: dir.join("db.sqlite"), attachments: dir.join("files"), read_only: false };
        tracker::add_journal(&p, &json!({"id":"j","name":"Journal","issn_print":"1234-567X",
            "impact_factor":3.8})).unwrap();
        let current = || tracker::list_journals(&p).unwrap().pop().unwrap();
        let original = current();
        assert!(save(&p, &original, 4.2, 2025).unwrap());
        let updated = current();
        let meta: Value = serde_json::from_str(updated["metadata_json"].as_str().unwrap()).unwrap();
        assert_eq!(meta["jcr_year"], 2025);
        assert_eq!(updated["impact_factor"], 4.2);
        assert!(!save(&p, &updated, 1., 2024).unwrap());
        let revision = journal_edit::get(&p, "j").unwrap();
        assert!(journal_edit::edit(&p, "j", &json!({"base_revision":revision["revision"],
            "impact_factor":6.2, "jcr_year":2024})).is_err());
        let imported = journal_edit::edit(&p, "j", &json!({"base_revision":revision["revision"],
            "impact_factor":0, "jcr_year":2025})).unwrap();
        assert_eq!(current()["impact_factor"], 0.);
        let edited = journal_edit::edit(&p, "j", &json!({"base_revision":imported["revision"],
            "impact_factor":9.0})).unwrap();
        assert!(!save(&p, &updated, 5., 2026).unwrap());
        assert!(!current()["metadata_json"].as_str().unwrap().contains("jcr_year"));
        journal_edit::edit(&p, "j", &json!({"base_revision":edited["revision"],
            "issn_print":"1111-2222"})).unwrap();
        assert!(!save(&p, &updated, 1., 2026).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
