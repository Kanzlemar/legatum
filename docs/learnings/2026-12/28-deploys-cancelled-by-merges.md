## 2026-12-28: merges came faster than a deploy, so the site stopped updating

- Cause: `deploy-web.yml` had `cancel-in-progress: true`. A deploy takes 14 to 18 minutes. On 2026-12-27 merges to `master` landed about every 10, and each one cancelled the deploy before it. No deploy finished for over 4 hours after 20:47 UTC, with at least 20 cancelled in a row.
- Nothing went red: the runs ended `cancelled`, not `failure`. To check deploy health, look at the age of the last `success` (`gh run list --workflow deploy-web.yml --status success --limit 1`), not only at whether the latest run failed.
- Fix: `cancel-in-progress: false`. The running deploy finishes and GitHub keeps only the newest waiting run, so a burst of merges costs one more deploy, not one each.
- Rule: a job that must finish to be useful, and takes longer than the gap between its triggers, must not cancel itself.
