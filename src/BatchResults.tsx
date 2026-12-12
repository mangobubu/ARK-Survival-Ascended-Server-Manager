import { Tag, Typography } from 'antd'
import type { BatchOutcome } from './backendApi'
import type { ServerInstance } from './types'

export default function BatchResults({ instances, outcomes }: { instances: ServerInstance[]; outcomes: BatchOutcome[] }) {
  const names = new Map(instances.map(item => [item.id, item.name]))
  const skipped = outcomes.filter(item => item.skipped).length
  const success = outcomes.filter(item => item.ok).length
  const failed = outcomes.length - skipped - success
  return <div className="batch-results" role="status">
    <Typography.Text strong>成功 {success} 台 · 失败 {failed} 台{skipped ? ` · 跳过 ${skipped} 台` : ''}</Typography.Text>
    <div className="batch-results__list themed-scrollbar">
      {outcomes.map(({ instanceId, ok, message, skipped }) => <div key={instanceId}>
        <Tag color={skipped ? 'default' : ok ? 'success' : 'error'}>{skipped ? '跳过' : ok ? '成功' : '失败'}</Tag>
        <strong>{names.get(instanceId) ?? instanceId}</strong> · {message}
      </div>)}
    </div>
  </div>
}
