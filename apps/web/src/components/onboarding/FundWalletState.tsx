"use client";

import { useState } from "react";

const FRIENDBOT_URL = "https://friendbot.stellar.org";

// State 3a: Connected, zero balance — fund first
export function FundWalletState({
  address,
  status,
  onRetry,
  onFunded,
}: {
  address: string;
  status: "zero" | "unavailable" | "malformed";
  onRetry: () => void;
  onFunded: () => void;
}) {
  const [error, setError] = useState<string | null>(null);

  async function handleFriendbot() {
    setError(null);
    try {
      const res = await fetch(`${FRIENDBOT_URL}?addr=${encodeURIComponent(address)}`);
      if (!res.ok) throw new Error();
      onFunded();
    } catch {
      setError("Friendbot could not fund this wallet. Please try again.");
    }
  }

  if (status !== "zero") {
    return (
      <div className="flex flex-col items-center text-center gap-4">
        <h2 className="text-2xl font-bold">Balance unknown</h2>
        <p role="alert" className="text-[var(--text-muted)] max-w-xs">
          {status === "unavailable"
            ? "We could not reach the network to check your balance."
            : "The network returned a balance we could not read."}
        </p>
        <button onClick={onRetry} className="btn-primary">
          Check again
        </button>
        <button onClick={onFunded} className="text-sm text-[var(--text-muted)] underline">
          Continue anyway →
        </button>
      </div>
    );
  }

  return (
    <div className="flex flex-col items-center text-center gap-6">
      <div className="text-5xl">💸</div>
      <div>
        <h2 className="text-2xl font-bold mb-2">Fund Your Testnet Wallet</h2>
        <p className="text-[var(--text-muted)] max-w-xs">
          Your wallet has no XLM. Use the Friendbot faucet to get testnet funds so you can create a
          profile and interact with Kovara.
        </p>
        <p className="mt-3 font-mono text-xs text-[var(--text-muted)] break-all">{address}</p>
      </div>
      {error && (
        <p role="alert" className="text-sm text-red-400">
          {error}
        </p>
      )}
      <button onClick={handleFriendbot} className="btn-primary">
        Fund with Friendbot
      </button>
      <button onClick={onFunded} className="text-sm text-[var(--text-muted)] underline">
        I already have funds →
      </button>
    </div>
  );
}
