# Anti-Slop Defaults

Avoid generic AI design habits while keeping every rule customizable in `style.json`.

## Guardrails to Check
- **Typography**: Avoid falling back to default system or overused placeholder fonts unless the brand explicitly asks for them. Fetch or register intentional display, body, and mono families.
- **Copy**: Cut empty marketing clichés, filler subtitles, and repetitive uppercase eyebrow badges stacked above every heading.
- **Hierarchy**: Keep clear scale contrast between display headings, section titles, and body copy. Avoid flat near-equal font sizes.
- **Card Variety**: Do not stamp identical rectangular cards across every section. Vary rhythm, alignment, and information density to fit the content.

Edit `guardrails.anti_slop_banlist` in `style.json` whenever a project intentionally wants a different rule set.
