const BASE32 = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
/** StrKey version bytes: `G...` accounts and `C...` contracts. */
const ACCOUNT = 6 << 3;
const CONTRACT = 2 << 3;

/** CRC16-XModem, the checksum StrKey appends. */
function crc16(bytes: number[]): number {
  let crc = 0;
  for (const byte of bytes) {
    crc ^= byte << 8;
    for (let i = 0; i < 8; i += 1) {
      crc = crc & 0x8000 ? ((crc << 1) ^ 0x1021) & 0xffff : (crc << 1) & 0xffff;
    }
  }
  return crc;
}

/** Checks the alphabet, length, version byte and checksum of a Stellar address. */
export function isValidStellarAddress(
  address: string,
  { allowContract = false }: { allowContract?: boolean } = {},
): boolean {
  if (address.length !== 56) return false;
  const bytes: number[] = [];
  let buffer = 0;
  let bits = 0;
  for (const char of address) {
    const index = BASE32.indexOf(char);
    if (index < 0) return false;
    buffer = ((buffer << 5) | index) & 0xfff;
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      bytes.push((buffer >> bits) & 0xff);
    }
  }
  const payload = bytes.slice(0, 33);
  const versionOk = payload[0] === ACCOUNT || (allowContract && payload[0] === CONTRACT);
  return versionOk && crc16(payload) === (bytes[33] | (bytes[34] << 8));
}
