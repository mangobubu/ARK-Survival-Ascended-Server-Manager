import { useRef, useState } from 'react'
import { Alert, Button, Checkbox, Input, Modal, Radio, Space, Spin, Typography } from 'antd'
import { FolderOpenOutlined, ImportOutlined } from '@ant-design/icons'
import { importProfiles, previewProfileImport } from './backendApi'
import type { ProfileAnswer, ProfileDecision, ProfileImportFile, ProfileIssue, ProfileOutcome, ProfilePreview } from './types'

type Answers = Record<string, Record<string, ProfileAnswer>>

async function readFiles(input: File[]) {
  const files = input.filter(file => /\.profile$/i.test(file.name) && (!file.webkitRelativePath || file.webkitRelativePath.split('/').length === 2))
  if (!files.length) throw new Error('所选位置没有 .profile 文件，请选择 Profiles 文件夹本身。')
  if (files.reduce((sum, file) => sum + file.size, 0) > 8 * 1024 * 1024) throw new Error('每批配置文件合计不能超过 8 MB。')
  return Promise.all(files.sort((a, b) => a.name.localeCompare(b.name)).map(async file => {
    const bytes = new Uint8Array(await file.arrayBuffer())
    const encoding = bytes[0] === 255 && bytes[1] === 254 ? 'utf-16le' : bytes[0] === 254 && bytes[1] === 255 ? 'utf-16be' : 'utf-8'
    return { name: file.name, content: new TextDecoder(encoding).decode(bytes) }
  }))
}

function answered(issue: ProfileIssue, value?: ProfileAnswer) {
  if (!value) return false
  if ('source' in value) return issue.choices.some(choice => choice.source === value.source)
  const text = value.text.trim()
  if (issue.key === 'gamePort' || issue.key === 'rconPort') return /^\d+$/.test(text) && Number(text) >= 1024 && Number(text) <= 65535
  if (issue.key === 'maxPlayers') return /^\d+$/.test(text) && Number(text) > 0 && Number(text) <= 4294967295
  if (issue.key === 'mapCode') return /^[\p{L}\p{N}_./-]+$/u.test(text)
  if (issue.key === 'mode') return text === 'PvE' || text === 'PvP'
  if (issue.key === 'mods') return !text || /^\d+(?:\s*,\s*\d+)*$/.test(text)
  if (issue.key === 'altSaveDirectoryName' && !text) return true
  return Boolean(text)
}

function Field({ issue, answer, onChange }: { issue: ProfileIssue; answer?: ProfileAnswer; onChange: (value: ProfileAnswer) => void }) {
  const manual = !issue.choices.length || (answer && 'text' in answer)
  const content = answer && 'text' in answer ? answer.text : ''
  return (
    <div className="profile-import-field">
      <strong>{issue.label}</strong>
      <Typography.Text type="secondary">{issue.reason}</Typography.Text>
      {!!issue.choices.length && (
        <Radio.Group aria-label={issue.label} value={answer && 'source' in answer ? answer.source : manual ? 'manual' : undefined}
          onChange={event => onChange(event.target.value === 'manual' ? { text: '' } : { source: event.target.value })}>
          <Space orientation="vertical" size={2}>
            {issue.choices.map(choice => <Radio key={choice.source} value={choice.source}>
              {choice.source}{!issue.secret && ' · ' + (choice.value || (issue.key === 'altSaveDirectoryName' ? '默认目录 SavedArks' : '空值'))}
            </Radio>)}
            {issue.key !== 'missingIni' && <Radio value="manual">手动填写</Radio>}
          </Space>
        </Radio.Group>
      )}
      {manual && (issue.secret
        ? <Input.Password autoComplete="new-password" aria-label={issue.label} value={content} onChange={e => onChange({ text: e.target.value })} />
        : issue.key === 'mode'
          ? <Radio.Group aria-label="游戏模式" options={['PvE', 'PvP']} value={content} onChange={e => onChange({ text: e.target.value })} />
          : <Input aria-label={issue.label} value={content} placeholder={issue.key === 'mods' ? '按加载顺序输入 MOD ID，用逗号分隔' : issue.label}
              onChange={e => onChange({ text: e.target.value })} />)}
    </div>
  )
}

export default function ProfileImportDialog({ onClose, onImported }: { onClose: () => void; onImported: () => Promise<unknown> }) {
  const folder = useRef<HTMLInputElement>(null)
  const picker = useRef<HTMLInputElement>(null)
  const sourceFiles = useRef<File[]>([])
  const [files, setFiles] = useState<ProfileImportFile[]>([])
  const [rows, setRows] = useState<ProfilePreview[]>([])
  const [answers, setAnswers] = useState<Answers>({})
  const [excluded, setExcluded] = useState<string[]>([])
  const [paths, setPaths] = useState<Record<string, string>>({})
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [outcomes, setOutcomes] = useState<ProfileOutcome[]>([])
  const selected = rows.filter(row => !row.skipped && !row.error && !excluded.includes(row.fileName))
  const ready = rows.filter(row => !row.error && !row.skipped && !row.issues.length)
  const review = rows.filter(row => !row.error && !row.skipped && row.issues.length > 0)
  const errors = rows.filter(row => row.error)
  const unresolved = selected.some(row => row.issues.some(issue => !answered(issue, answers[row.fileName]?.[issue.key])))

  async function preview(input?: File[]) {
    if (input?.length === 0) return
    setBusy(true)
    setError('')
    if (input) { setRows([]); setFiles([]); setOutcomes([]) }
    try {
      const originals = await readFiles(input ?? sourceFiles.current)
      const next = input ? originals : originals.map(file => ({ ...file, installPath: paths[file.name]?.trim() || files.find(previous => previous.name === file.name)?.installPath }))
      const previews = await previewProfileImport(next)
      const keep = (row: ProfilePreview) => !input && rows.some(old => old.fileName === row.fileName && old.revision === row.revision)
      setAnswers(Object.fromEntries(previews.filter(keep).map(row => [row.fileName, answers[row.fileName] ?? {}])))
      setExcluded(input ? [] : excluded)
      if (input) { sourceFiles.current = input; setPaths({}) }
      setOutcomes([])
      setFiles(next)
      setRows(previews)
    } catch (e) {
      setError(String(e))
    } finally { setBusy(false) }
  }

  async function submit() {
    if (busy || unresolved || !selected.length) return
    setBusy(true)
    setError('')
    try {
      const decisions: Record<string, ProfileDecision> = Object.fromEntries(selected.map(row => [row.fileName, {
        revision: row.revision, answers: answers[row.fileName] ?? {},
      }]))
      const current = await readFiles(sourceFiles.current)
      const results = await importProfiles(current.map(file => ({ ...file, installPath: files.find(previous => previous.name === file.name)?.installPath })), decisions)
      setOutcomes(results)
      if (results.some(row => row.status === 'imported')) await onImported()
    } catch (e) { setError(String(e)) }
    finally { setBusy(false) }
  }

  const result = outcomes.length > 0
  return <Modal open title="批量导入 .profile" width={740} mask={{ closable: !busy }} closable={!busy} keyboard={!busy}
    cancelButtonProps={{ disabled: busy }} cancelText={result ? '关闭' : '取消'}
    okText={result ? '重新预览' : '导入选中的 ' + selected.length + ' 个实例'}
    okButtonProps={{ disabled: !result && (!selected.length || unresolved), loading: busy }}
    onCancel={() => { if (!busy) onClose() }} onOk={() => void (result ? preview() : submit())}>
    <div className="profile-import">
      <Space wrap>
        <Button icon={<FolderOpenOutlined />} disabled={busy} onClick={() => folder.current?.click()}>选择 Profiles 文件夹</Button>
        <Button icon={<ImportOutlined />} disabled={busy} onClick={() => picker.current?.click()}>选择多个 .profile 文件</Button>
        {!!rows.length && !result && <Button disabled={busy} onClick={() => void preview()}>重新预览</Button>}
      </Space>
      <input ref={el => { folder.current = el; el?.setAttribute('webkitdirectory', '') }} type="file" multiple hidden aria-label="选择配置文件夹"
        onChange={e => { const input = Array.from(e.target.files ?? []); e.target.value = ''; void preview(input) }} />
      <input ref={picker} type="file" accept=".profile" multiple hidden aria-label="选择配置文件"
        onChange={e => { const input = Array.from(e.target.files ?? []); e.target.value = ''; void preview(input) }} />
      {!!error && <Alert type="error" showIcon title={error} />}
      {result ? <>
        <Typography.Text strong>已导入 {outcomes.filter(r => r.status === 'imported').length} 个，跳过 {outcomes.filter(r => r.status === 'skipped').length} 个，失败 {outcomes.filter(r => r.status === 'failed').length} 个</Typography.Text>
        {outcomes.filter(r => r.status === 'failed').map(row => <Alert key={row.fileName} type="error" title={row.fileName} description={row.message} />)}
      </> : <Spin spinning={busy}>
        <div className="profile-import-body">
          {rows.length ? <>
            <Typography.Text strong>{ready.length} 个可直接导入，{review.length} 个待确认，{rows.filter(row => row.skipped).length} 个已登记，{errors.length} 个无法读取</Typography.Text>
            {ready.length > 0 && <details><summary>可直接导入的实例</summary><ul>{ready.map(row => <li key={row.fileName}>
              <Checkbox checked={!excluded.includes(row.fileName)} onChange={e => setExcluded(e.target.checked ? excluded.filter(name => name !== row.fileName) : [...excluded, row.fileName])}>{row.name}</Checkbox> <Typography.Text type="secondary">{row.installPath}</Typography.Text>
            </li>)}</ul></details>}
            {errors.map(row => <div key={row.fileName}><Alert showIcon type="warning" title={row.name} description={row.error} />
              {row.needsPath && <Space.Compact block><Input aria-label={row.name + ' 安装目录'} placeholder="运行主机上的 ASA 安装目录" value={paths[row.fileName] ?? ''}
                onChange={e => setPaths({ ...paths, [row.fileName]: e.target.value })} /><Button disabled={busy || !paths[row.fileName]?.trim()} onClick={() => void preview()}>重读目录</Button></Space.Compact>}
            </div>)}
            {review.map(row => <section className="profile-import-row" key={row.fileName}>
              <Checkbox checked={!excluded.includes(row.fileName)} onChange={e => setExcluded(e.target.checked ? excluded.filter(name => name !== row.fileName) : [...excluded, row.fileName])}>{row.name}</Checkbox>
              <Typography.Text type="secondary">{row.installPath}</Typography.Text>
              {!excluded.includes(row.fileName) && row.issues.map(issue => <Field key={issue.key} issue={issue} answer={answers[row.fileName]?.[issue.key]}
                onChange={value => setAnswers(prev => ({ ...prev, [row.fileName]: { ...prev[row.fileName], [issue.key]: value } }))} />)}
            </section>)}
          </> : <Typography.Text type="secondary">选择旧管理器的配置后，将与运行主机上的 INI、地图存档和最近启动日志核对。</Typography.Text>}
        </div>
      </Spin>}
      {rows.some(row => row.apiSetup) && <Typography.Text type="secondary">部分实例启用了 ASA Server API，但目录中缺少加载所需的文件。请在开服前打开实例的「更多」菜单，部署或更新 API。</Typography.Text>}
      {rows.some(row => row.legacyWipeSchedule) && <Typography.Text type="secondary">旧管理器中启用的定时清野任务需单独安排。</Typography.Text>}
      {!result && !!selected.length && <Typography.Text type="secondary">确认导入会创建实例并写回原目录的 INI。请先停止对应旧服。导入完成后保持停服。</Typography.Text>}
    </div>
  </Modal>
}
