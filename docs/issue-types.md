# Issue Types

Run this for the live list:

```bash
dart-decimate schema --format json | jq .issue_types
```

Current issue types:

```text
dead-file
unused-export
unused-type
private-type-leak
unused-enum-member
unused-class-member
duplicate-export
route-collision
mixed-go-router-style
private-widget-class
widget-top-level-function-boundary
unused-widget-param
unrendered-widget
missing-context-mounted-after-await
missing-entry-point
circular-dependency
re-export-cycle
boundary-violation
boundary-coverage
boundary-call-violation
policy-violation
unresolved-dependency
part-of-violation
unused-dependency
unused-dev-dependency
dev-dependency-in-production
test-only-dependency
unused-dependency-override
misconfigured-dependency-override
package-cycle
unlisted-dependency
private-src-import
code-duplication
high-cyclomatic-complexity
high-cognitive-complexity
high-complexity
coverage-gap
high-crap-score
health-hotspot
refactoring-target
raw-flutter-style-value
near-duplicate-theme-token
unused-theme-extension-token
feature-flag
security-candidate
stale-suppression
missing-suppression-reason
```
