#!/usr/bin/env bash
# One question to the live Worker (infra/ask). Opens an issue when no answer comes, and closes it when one does.
# Needs ASK_URL, GH_TOKEN and RUN (this run's link). Called by .github/workflows/ask-check.yml.
set -euo pipefail
title="Claude has stopped answering typed questions"
body=$(jq -c '{rules: .saveVersion, question: "how do I heal my units?", facts: [{id: "heal", question: "How do I heal my units?", text: "Leave the unit alone. A unit that does not move or fight heals each turn.", can_show: false}]}' app/src/rules.generated.json)
for try in 1 2 3; do
  code=$(curl -sS -m 30 -o reply.json -w '%{http_code}' -H 'Origin: https://playlegatum.com' -H 'Content-Type: application/json' -d "$body" "${ASK_URL%/}/v1/ask") || code=000
  # Only fixed words leave the reply: it goes into a public issue.
  if [ "$code" = 200 ] && jq -e '.answer | type == "string"' reply.json >/dev/null 2>&1; then why=; break; fi
  why=$(jq -r '.error // "no answer"' reply.json 2>/dev/null | grep -xE 'credit|key|busy|answer|rules|off|today|no answer' || echo 'no reply')
  [ "$try" = 3 ] || sleep "${ASK_CHECK_WAIT:-60}"
done
open=$(gh issue list --state open --search "in:title \"$title\"" --json number,title --jq ".[] | select(.title == \"$title\") | .number" | head -1)
if [ -z "$why" ]; then
  echo "Claude answered."
  [ -z "$open" ] || gh issue close "$open" --comment "Claude is answering again: $RUN"
  exit 0
fi
case $why in
  credit) fix="The Anthropic account is out of credit or at its spending limit. Check Billing in the Claude Console. Answers come back with the next credit." ;;
  key) fix="Anthropic refused the key. Make a new one and set it with \`npx wrangler secret put ANTHROPIC_API_KEY\` in \`infra/ask\`." ;;
  off) fix="The Worker has no key. Set it with \`npx wrangler secret put ANTHROPIC_API_KEY\` in \`infra/ask\`." ;;
  today) fix="All of today's questions are used. If this repeats, raise \`MAX_QUESTIONS_PER_DAY\` in \`infra/ask/wrangler.jsonc\`." ;;
  rules) fix="The Worker holds other rules than master. Run **Typed questions** on master to deploy it." ;;
  busy) fix="Anthropic was busy three times in a row. Nothing to do unless this repeats." ;;
  *) fix="The Worker gave no usable reply (HTTP $code). Check it, and Cloudflare's spending limit." ;;
esac
echo "::error::$why (HTTP $code)"
[ -n "$open" ] || gh issue create --title "$title" --assignee samcorcos --label needs-human --body "@samcorcos the daily check got no answer: **$why**. $fix

Players are told Claude can't answer, and get the written answer if there is one. This issue closes itself when Claude answers again. [Run]($RUN)

Written by the Typed questions check workflow."
exit 1
