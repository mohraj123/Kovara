"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";
import { useEffect, useRef, useState } from "react";
import { useWallet } from "@/hooks/useWallet";

/** Truncates a Stellar address to G…XXXX format */
function truncateAddress(address: string): string {
  return `${address.slice(0, 4)}…${address.slice(-4)}`;
}

export function NavBar() {
  const { address, connected, network, connect, disconnect, provider, availableProviders, setProvider } =
    useWallet();
  const [menuOpen, setMenuOpen] = useState(false);
  const menuButtonRef = useRef<HTMLButtonElement>(null);
  const pathname = usePathname();

  // Close after navigating, whatever triggered it.
  useEffect(() => setMenuOpen(false), [pathname]);

  useEffect(() => {
    if (!menuOpen) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setMenuOpen(false);
      menuButtonRef.current?.focus();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [menuOpen]);

  return (
    <header className="sticky top-0 z-50 w-full border-b border-[var(--border)] bg-[var(--background)]/80 backdrop-blur-sm">
      <nav className="mx-auto flex max-w-5xl items-center justify-between px-4 py-3">
        {/* Brand */}
        <Link
          href="/"
          className="text-xl font-extrabold tracking-tight text-violet-500 hover:text-violet-400 transition-colors"
        >
          Kovara
        </Link>

        {/* Center: navigation links (post creation route is wallet-gated) */}
        <ul className="hidden items-center gap-1 sm:flex" aria-label="Primary">
          <li>
            {connected ? (
              <Link
                href="/post/new"
                className="rounded-lg px-3 py-1.5 text-sm font-medium transition-colors hover:bg-[var(--muted)] hover:text-violet-300"
                aria-label="Create a new post (wallet connected)"
              >
                New Post
              </Link>
            ) : (
              <span
                aria-disabled="true"
                title="Connect your wallet to create a post"
                className="cursor-not-allowed rounded-lg px-3 py-1.5 text-sm font-medium text-[var(--text-muted)] opacity-60"
              >
                New Post
              </span>
            )}
          </li>
          <li>
            <Link
              href="/explore"
              className="rounded-lg px-3 py-1.5 text-sm font-medium transition-colors hover:bg-[var(--muted)] hover:text-violet-300"
            >
              Explore
            </Link>
          </li>
        </ul>

        <button
          ref={menuButtonRef}
          type="button"
          className="rounded-lg border border-[var(--border)] px-3 py-1.5 text-sm sm:hidden"
          aria-expanded={menuOpen}
          aria-controls="mobile-menu"
          onClick={() => setMenuOpen((open) => !open)}
        >
          Menu
        </button>

        {/* Right side */}
        <div className="flex items-center gap-3">
          {connected && address ? (
            <>
              {/* Network badge */}
              {network && (
                <span className="hidden sm:inline-flex items-center rounded-full bg-violet-900/40 px-2.5 py-0.5 text-xs font-medium text-violet-300 border border-violet-700/50">
                  {network}
                </span>
              )}

              {/* Address chip */}
              <span
                className="font-mono text-sm text-[var(--foreground)] bg-[var(--muted)] border border-[var(--border)] rounded-lg px-3 py-1.5 select-all"
                title={address}
                aria-label={`Connected address: ${address}`}
              >
                {truncateAddress(address)}
              </span>

              {/* Disconnect */}
              <button
                type="button"
                onClick={disconnect}
                className="rounded-lg border border-[var(--border)] px-3 py-1.5 text-sm font-medium text-[var(--text-muted)] hover:border-red-500/60 hover:text-red-400 transition-colors"
                aria-label="Disconnect wallet"
              >
                Disconnect
              </button>
            </>
          ) : (
            <div className="flex items-center gap-2">
              <label className="sr-only" htmlFor="wallet-provider-select">
                Choose wallet provider
              </label>
              <select
                id="wallet-provider-select"
                value={provider ?? availableProviders[0] ?? "freighter"}
                onChange={(event) => setProvider(event.target.value as "freighter" | "walletconnect")}
                className="rounded-lg border border-[var(--border)] bg-[var(--background)] px-3 py-1.5 text-sm"
              >
                {availableProviders.map((option) => (
                  <option key={option} value={option}>
                    {option === "freighter" ? "Freighter" : "WalletConnect"}
                  </option>
                ))}
              </select>
              <button
                type="button"
                onClick={() => void connect(provider ?? undefined)}
                className="rounded-lg bg-violet-600 px-4 py-1.5 text-sm font-semibold text-white hover:bg-violet-500 transition-colors"
                aria-label="Connect wallet"
              >
                Connect Wallet
              </button>
            </div>
          )}
        </div>
      </nav>

      {menuOpen && (
        <ul
          id="mobile-menu"
          aria-label="Primary"
          className="flex flex-col border-t border-[var(--border)] px-4 py-2 sm:hidden"
        >
          {connected && (
            <li>
              <Link
                href="/post/new"
                onClick={() => setMenuOpen(false)}
                className="block rounded-lg px-3 py-3 text-sm font-medium"
              >
                New Post
              </Link>
            </li>
          )}
          <li>
            <Link
              href="/explore"
              onClick={() => setMenuOpen(false)}
              className="block rounded-lg px-3 py-3 text-sm font-medium"
            >
              Explore
            </Link>
          </li>
        </ul>
      )}
    </header>
  );
}
