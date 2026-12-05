export const useStoreFlag = '-usestore'
export const transferBackupFlag = '-BackupTransferPlayerDatas'

// 保留参数原文，引号中的空格和转义引号按后端 launch_arg_tokens 的规则处理。
export function launchArgumentTokens(text: string): string[] {
  const tokens: string[] = []
  let start = 0
  let quoted = false
  let backslashes = 0
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]
    if (ch === '"' && backslashes % 2 === 0) quoted = !quoted
    if (!quoted && /\s/u.test(ch)) {
      if (start < i) tokens.push(text.slice(start, i))
      start = i + 1
    }
    backslashes = ch === '\\' ? backslashes + 1 : 0
  }
  if (start < text.length) tokens.push(text.slice(start))
  return tokens
}

function matchesFlag(token: string, flag: string) {
  return token.replaceAll('"', '').toLowerCase() === flag.toLowerCase()
}

export function hasLaunchFlag(tokens: string[], flag: string) {
  return tokens.some(token => matchesFlag(token, flag))
}

export function setPlayerStorageFlag(tokens: string[], flag: string, enabled: boolean) {
  const disableBackup = flag === useStoreFlag && !enabled
  const remaining = tokens.filter(token => !matchesFlag(token, flag)
    && !(disableBackup && matchesFlag(token, transferBackupFlag)))
  if (enabled) remaining.unshift(flag)
  return remaining.join(' ')
}
