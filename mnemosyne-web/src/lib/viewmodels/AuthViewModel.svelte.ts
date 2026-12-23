/**
 * Session state (MVVM). Entitlement is probed against the API — the token's
 * claims are opaque to the frontend; the backend is the authority (spec: auth).
 */
import type { CyberdyneAuthService } from '$lib/auth/cyberdyneAuthService';
import { ApiError } from '$lib/api/http';
import type { GitHubApi, RepositoriesApi } from '$lib/api/mnemosyneApi';

export type EntitlementState = 'unknown' | 'entitled' | 'denied';

export class AuthViewModel {
  signedIn = $state(false);
  displayName = $state<string | null>(null);
  entitlement = $state<EntitlementState>('unknown');
  loading = $state(true);
  signInError = $state<string | null>(null);
  /** Only administrators see settings and what changes repositories. The API decides. */
  isAdmin = $state(false);

  constructor(
    private auth: CyberdyneAuthService,
    private repositoriesApi: RepositoriesApi,
    private githubApi?: GitHubApi
  ) {}

  async initialize(): Promise<void> {
    this.loading = true;
    try {
      const user = await this.auth.getUser();
      this.signedIn = !!user && !user.expired;
      this.displayName = (user?.profile?.name ?? user?.profile?.email ?? null) as string | null;
      if (this.signedIn) await this.probeEntitlement();
    } finally {
      this.loading = false;
    }
  }

  private async probeEntitlement(): Promise<void> {
    try {
      await this.repositoriesApi.list(1, 1);
      this.entitlement = 'entitled';
      await this.probeAdmin();
    } catch (error) {
      if (error instanceof ApiError && error.status === 403) {
        this.entitlement = 'denied';
      } else if (error instanceof ApiError && error.status === 401) {
        this.signedIn = false;
      } else {
        this.entitlement = 'unknown';
      }
    }
  }

  private async probeAdmin(): Promise<void> {
    try {
      await this.githubApi?.listConnections();
      this.isAdmin = this.githubApi !== undefined;
    } catch (error) {
      // An outage must not hide the settings; a refusal does.
      this.isAdmin = !(error instanceof ApiError && error.status === 403);
    }
  }

  async signIn(returnTo?: string): Promise<void> {
    this.signInError = null;
    try {
      await this.auth.signIn(returnTo);
    } catch (error) {
      // signinRedirect failing (e.g. discovery fetch blocked by CORS) must be
      // visible, not a dead button (prod bug 2026-07-07).
      this.signInError = error instanceof Error ? error.message : String(error);
    }
  }

  async signOut(): Promise<void> {
    await this.auth.signOut();
    this.signedIn = false;
    this.displayName = null;
    this.entitlement = 'unknown';
  }
}
