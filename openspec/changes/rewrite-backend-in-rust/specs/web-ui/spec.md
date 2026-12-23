# Spec Delta

## MODIFIED Requirements

### Requirement: HTTP security headers

Every response from the web application SHALL carry a Content-Security-Policy, `X-Frame-Options`, `X-Content-Type-Options: nosniff`, `Referrer-Policy`, and `Strict-Transport-Security`. The Content-Security-Policy SHALL set `default-src 'self'`, `object-src 'none'`, `base-uri 'none'`, `frame-ancestors 'self'`, and a `script-src` that does NOT allow `'unsafe-inline'` (inline scripts allowed only via per-response nonce/hash). The policy SHALL permit the configured API base origin and CyberdyneAuth issuer origin in `connect-src`/`frame-src` so the OIDC sign-in, token exchange, and silent renew continue to work.

#### Scenario: Response carries a strict CSP and hardening headers
- **WHEN** the browser requests any page of the web app
- **THEN** the response SHALL include a Content-Security-Policy with
  `default-src 'self'` and a nonce-based or hash-based `script-src` without `'unsafe-inline'`,
  plus `X-Frame-Options`, `X-Content-Type-Options: nosniff`, `Referrer-Policy`,
  and `Strict-Transport-Security`

#### Scenario: OIDC flow is not broken by CSP
- **WHEN** the app performs the CyberdyneAuth token exchange and silent renew
- **THEN** the CSP `connect-src`/`frame-src` SHALL allow the auth issuer origin
  so authentication succeeds
