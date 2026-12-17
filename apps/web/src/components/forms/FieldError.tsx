import { describeTransactionError } from "@/lib/transactionErrors";

interface FieldErrorProps {
  id: string;
  message?: string;
}

/**
 * Accessible inline validation error message.
 * Pair with `aria-describedby={id}` and `aria-invalid` on the input.
 */
export function FieldError({ id, message }: FieldErrorProps) {
  if (!message) return null;
  return (
    <p id={id} role="alert" aria-live="polite" className="mt-1 text-sm text-red-600">
      {message}
    </p>
  );
}

/** A failed transaction: what happened and, when recognised, what to do next. */
export function TransactionError({ error }: { error: unknown }) {
  if (error === null || error === undefined) return null;
  const { message, nextStep } = describeTransactionError(error);
  return (
    <div role="alert" className="rounded-md bg-red-50 px-4 py-3 text-sm text-red-700">
      <p className="break-words">{message}</p>
      {nextStep && <p className="mt-1 font-medium">{nextStep}</p>}
    </div>
  );
}
