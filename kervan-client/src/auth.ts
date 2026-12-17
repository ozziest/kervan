/**
 * Signing in with a bearer token: `createClient({ baseURL, auth: bearer({ refresh: "auth/refresh" }) })`.
 *
 * The client sends the access token and, when the server says it has expired, refreshes it once
 * and sends the request again. Requests that fail at the same moment wait for that one refresh:
 * with a rotating refresh token, a second refresh would send a used token, and the server would
 * end the whole sign-in (`auth.refresh_reused`).
 *
 * Nothing happens on its own: you hand a sign-in to `auth.signIn(answer)` and end it with
 * `auth.signOut()`.
 */

import { KervanError } from "./errors.ts";

/** What the client keeps. `refreshToken` is missing when the server keeps it in a cookie. */
export interface Tokens {
  accessToken: string;
  refreshToken?: string | undefined;
}

/** Where tokens are kept. In memory by default (gone when the page reloads). */
export interface TokenStorage {
  get(): Tokens | null | Promise<Tokens | null>;
  set(tokens: Tokens | null): void | Promise<void>;
}

export interface BearerOptions {
  /**
   * The refresh route after the base URL (`"auth/refresh"`). Without it, an expired token signs
   * the user out.
   */
  refresh?: string;
  /** Where tokens are kept: `localStorage`, a secure store on mobile .. In memory by default. */
  storage?: TokenStorage;
  /**
   * The sign-in is over: the refresh token was refused (`auth.refresh_invalid`,
   * `auth.refresh_reused`), or the token expired and there is no `refresh`. The tokens are already
   * removed; show the sign-in screen.
   */
  onSignedOut?: (error: KervanError) => void | Promise<void>;
}

/** Sends one request to the API, without the access token; the answer's JSON. */
export type Refresher = (path: string, body: unknown) => Promise<unknown>;

/** How a client signs its requests. `bearer(..)` makes one. */
export interface ClientAuth {
  /** Headers for the next request, and the token they carry (`undefined`: none). */
  authorize(): Promise<{ headers: Record<string, string>; token: string | undefined }>;
  /** After `error` to a request sent with `token`: `true` sends the request once more. */
  recover(error: KervanError, token: string, refresh: Refresher): Promise<boolean>;
}

export interface BearerAuth extends ClientAuth {
  /**
   * Keeps a sign-in: the body of `login`, `register` or `refresh`
   * (`{ access_token, refresh_token? }`).
   */
  signIn(answer: unknown): Promise<void>;
  /**
   * Forgets the tokens here. To end the sign-in on the server too, call its logout route first:
   * `api.request("POST", "auth/logout", { body: { refresh_token } })`.
   */
  signOut(): Promise<void>;
  /** The tokens kept now, or `null`. */
  tokens(): Promise<Tokens | null>;
}

/** A sign-in that ended: the server said the token (or the refresh token) is not valid. */
const EXPIRED = ["auth.expired", "auth.required"];

export function bearer(options: BearerOptions = {}): BearerAuth {
  const storage = options.storage ?? memory();
  let pending: Promise<boolean> | null = null;

  const signedOut = async (kept: Tokens, error: KervanError): Promise<false> => {
    const now = await storage.get();
    // A new sign-in may have come in meanwhile: keep it.
    if (now !== null && now.accessToken === kept.accessToken) {
      await storage.set(null);
    }
    await options.onSignedOut?.(error);
    return false;
  };

  const refreshOnce = async (kept: Tokens, path: string, refresh: Refresher): Promise<boolean> => {
    let answer: unknown;
    try {
      answer = await refresh(path, kept.refreshToken === undefined ? undefined : { refresh_token: kept.refreshToken });
    } catch (error) {
      if (error instanceof KervanError && error.status === 401) {
        return signedOut(kept, error);
      }
      throw error; // no answer, or a server error: the tokens may still be good
    }
    const tokens = read(answer);
    // A reusable refresh token (or one in a cookie) is not sent again: keep the one we have.
    await storage.set({ accessToken: tokens.accessToken, refreshToken: tokens.refreshToken ?? kept.refreshToken });
    return true;
  };

  return {
    async authorize() {
      const tokens = await storage.get();
      if (tokens === null) return { headers: {}, token: undefined };
      return { headers: { Authorization: `Bearer ${tokens.accessToken}` }, token: tokens.accessToken };
    },

    async recover(error, token, refresh) {
      if (error.status !== 401 || !EXPIRED.includes(error.code)) return false;
      const kept = await storage.get();
      if (kept === null) return false;
      if (kept.accessToken !== token) return true; // refreshed (or signed in again) meanwhile
      if (options.refresh === undefined) return signedOut(kept, error);
      const path = options.refresh;
      pending ??= refreshOnce(kept, path, refresh).finally(() => {
        pending = null;
      });
      return pending;
    },

    async signIn(answer) {
      await storage.set(read(answer));
    },

    async signOut() {
      await storage.set(null);
    },

    async tokens() {
      return storage.get();
    },
  };
}

function read(answer: unknown): Tokens {
  const body = answer as { access_token?: unknown; refresh_token?: unknown } | null;
  if (typeof body?.access_token !== "string" || body.access_token.length === 0) {
    throw new TypeError("signIn needs the answer of login, register or refresh: it has no access_token");
  }
  return {
    accessToken: body.access_token,
    refreshToken: typeof body.refresh_token === "string" ? body.refresh_token : undefined,
  };
}

function memory(): TokenStorage {
  let kept: Tokens | null = null;
  return {
    get: () => kept,
    set: (tokens) => {
      kept = tokens;
    },
  };
}
