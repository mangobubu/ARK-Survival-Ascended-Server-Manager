import { arkStackableItemOptions } from './arkStackableItemOptions'
import { arkStackableItemZhCategories, arkStackableItemZhLabels } from './arkStackableItemLocalizations'
import type { GlobalSettings, ItemStackOption } from './types'

export const stackableItemsByClass = new Map<string, ItemStackOption>(arkStackableItemOptions.map(item => [item.classString, item]))

type AppLanguage = GlobalSettings['language']

type ItemStackLanguageText = {
  defaultStackInOption: (defaultStackSize: number) => string
  defaultStackMeta: (defaultStackSize: number, category: string) => string
  previewPlaceholder: string
  unselectedItem: string
}

export const itemStackLanguageText: Record<AppLanguage, ItemStackLanguageText> = {
  'zh-CN': {
    defaultStackInOption: (defaultStackSize) => `默认 ${defaultStackSize}`,
    defaultStackMeta: (defaultStackSize, category) => `默认堆叠 ${defaultStackSize} · ${category}`,
    previewPlaceholder: '请选择物品后生成 ConfigOverrideItemMaxQuantity 预览',
    unselectedItem: '未选择物品',
  },
  'en-US': {
    defaultStackInOption: (defaultStackSize) => `Default ${defaultStackSize}`,
    defaultStackMeta: (defaultStackSize, category) => `Default stack ${defaultStackSize} · ${category}`,
    previewPlaceholder: 'Select an item to generate ConfigOverrideItemMaxQuantity preview',
    unselectedItem: 'No item selected',
  },
}

export function getItemStackItemLabel(item: ItemStackOption, language: AppLanguage) {
  return language === 'zh-CN' ? item.zhLabel ?? arkStackableItemZhLabels[item.classString] ?? item.label : item.label
}

export function getItemStackItemCategory(item: ItemStackOption, language: AppLanguage) {
  return language === 'zh-CN' ? item.zhCategory ?? arkStackableItemZhCategories[item.category] ?? item.category : item.category
}

export function formatStackableItemOptionLabel(item: ItemStackOption, language: AppLanguage) {
  const displayLabel = getItemStackItemLabel(item, language)
  const defaultStackText = itemStackLanguageText[language].defaultStackInOption(item.defaultStackSize)
  return language === 'zh-CN' ? `${displayLabel}（${defaultStackText}）` : `${displayLabel} (${defaultStackText})`
}
