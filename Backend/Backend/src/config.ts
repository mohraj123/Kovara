const DEFAULT_MAX_RETRY_TIME_MS = 30_000;
const MIN_RETRY_TIME_MS = 1_000;
const MAX_RETRY_TIME_MS = 300_000;

function getValidatedRetryTime(): number {
  const value = Number(process.env.MAX_RETRY_TIME_MS);

  if (
    !Number.isFinite(value) ||
    !Number.isInteger(value) ||
    value < MIN_RETRY_TIME_MS ||
    value > MAX_RETRY_TIME_MS
  ) {
    return DEFAULT_MAX_RETRY_TIME_MS;
  }

  return value;
}

export const config = {
  // Preserve your existing configuration settings.

  retry: {
    maxRetryTimeMs: getValidatedRetryTime(),
  },
};
