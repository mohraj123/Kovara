"use client";

import { useState, type FormEvent } from "react";
import { TransactionError } from "./FieldError";

interface TransactionFormProps {
  /** Signs and submits the transaction. Throw to report a failure. */
  onSubmit: () => Promise<void>;
  label?: string;
  disabled?: boolean;
}

export function TransactionForm({
  onSubmit,
  label = "Submit Transaction",
  disabled = false,
}: TransactionFormProps) {
  const [error, setError] = useState<unknown>(null);
  const [submitting, setSubmitting] = useState(false);

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      await onSubmit();
    } catch (err) {
      setError(err ?? "");
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <form onSubmit={handleSubmit} className="space-y-4">
      <TransactionError error={error} />
      <button
        type="submit"
        disabled={disabled || submitting}
        className="w-full rounded-md bg-blue-600 py-2 text-white disabled:opacity-60"
      >
        {submitting ? "Submitting\u2026" : label}
      </button>
    </form>
  );
}
