import { inheritedIniDefaults } from './asaIniFields'
import type { GlobalSettings, LogLine, MapSelection, ModItem, ServerConfig, ServerInstance } from './types'
import serverMapOptions from './serverMaps.json'

export const defaultGlobalSettings: GlobalSettings = {
  steamCmdPath: 'C:\\SteamCMD',
  serverStoragePath: 'D:\\ASA-Server',
  backupStoragePath: 'D:\\ASA-Backups',
  language: 'zh-CN',
  theme: 'dark',
  windowCloseBehavior: 'askEveryTime',
  globalToggleShortcutKey: 'A',
  hideTrayIconWhenMinimized: false,
  autoUpdateOnStart: true,
  maxConcurrentUpdates: 1,
  autoRestartOnCrash: true,
  maxBackupRetention: 7,
  curseforgeApiKey: '',
  curseforgeApiKeyConfigured: false,
  webManagementEnabled: false,
  webServerPort: 18080,
  webAdminUsername: 'admin',
  webAdminPassword: '',
  webAdminPasswordConfigured: false,
  webReverseProxyEnabled: false,
  webReverseProxyDomain: '',
  webReverseProxyPort: 18081,
  webReverseProxyOpenRestyPath: '',
  webHttpsEnabled: false,
  webAcmeAutoIssueEnabled: false,
  webAcmeDirectoryUrl: 'https://acme-v02.api.letsencrypt.org/directory',
  webAcmeAccountEmail: '',
  webAcmeTencentSecretId: '',
  webAcmeTencentSecretKey: '',
  webAcmeTencentSecretKeyConfigured: false,
  webLoginFailureBanThreshold: 5,
  webLoginFailureBanSeconds: 1800,
  webCaptchaCharset: 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789',
  webCaptchaFontSize: 32,
  webCaptchaNoisePoints: 24,
  webCaptchaLength: 4,
  webIpWhitelist: [
    { value: 'CN_MAINLAND', group: '默认', note: '内置中国大陆 IPv4 CIDR' },
  ],
}

export const initialInstances: ServerInstance[] = []

export { serverMapOptions }
export const serverMapsByCode = new Map(serverMapOptions.map((map) => [map.code, map]))

export function getMapSelection(code: string, name?: string | null): MapSelection {
  if (serverMapsByCode.has(code)) return { code, kind: 'official' }
  return { code, kind: name?.trim().toLowerCase() === 'fjordur' ? 'fjordur' : 'custom' }
}

export function resolveMapSelection(selection: MapSelection) {
  const code = selection.code.trim()
  return { code, name: selection.kind === 'fjordur' ? 'Fjordur' : serverMapsByCode.get(code)?.name ?? code }
}

export function mapSelectionError(selection?: MapSelection) {
  if (!selection) return '请选择地图'
  const code = selection.code.trim()
  if (!code) return '请输入模组地图代号'
  if (!/^[\p{L}\p{N}_./-]+$/u.test(code)) return '请输入单个关卡名或游戏资源路径'
  if (selection.kind === 'fjordur' && serverMapOptions.some(map => map.code.toLowerCase() === code.toLowerCase())) {
    return '该关卡已列在地图选项中，请选择对应地图'
  }
}

export function getActiveModIds(mapCode: string, mods: ModItem[]) {
  const required = serverMapsByCode.get(mapCode)?.requiredMod
  const enabled = mods.filter(mod => mod.enabled).map(mod => mod.id.trim()).filter(Boolean)
  return required ? [required, ...enabled.filter(id => id !== required)] : enabled
}

export function getInstanceMapDisplay(instance: Pick<ServerInstance, 'map' | 'mapCode'>, language: GlobalSettings['language']) {
  const map = serverMapsByCode.get(instance.mapCode)
  return {
    name: (language === 'zh-CN' ? map?.zhName : map?.name) ?? instance.map,
    glyph: map?.glyph ?? '◆',
  }
}

export const activeEventOptions = [
  {
    label: '推荐选项',
    options: [
      { label: '不启用（不追加 -ActiveEvent）', value: '' },
      { label: 'None - 禁用默认活动引用', value: 'None' },
      { label: 'WinterWonderland - Winter Wonderland 7（完整可用）', value: 'WinterWonderland' },
    ],
  },
  {
    label: '兼容保留（可能仅活动色彩仍有效）',
    options: [
      { label: 'Easter - Eggcellent Adventure 7', value: 'Easter' },
      { label: 'FearEvolved - Fear Evolved 6', value: 'FearEvolved' },
      { label: 'TurkeyTrial - Turkey Trial 6', value: 'TurkeyTrial' },
      { label: 'vday - Valentine’s EVO Event', value: 'vday' },
      { label: 'Summer - Summer EVO', value: 'Summer' },
      { label: 'PAX - PAX Party', value: 'PAX' },
    ],
  },
  {
    label: '已废弃（不可新选，仅用于识别旧配置）',
    options: [
      { label: 'ark7th - ARK 7th Anniversary（已废弃）', value: 'ark7th', disabled: true },
      { label: 'ARKaeology - ARKaeology（已废弃）', value: 'ARKaeology', disabled: true },
      { label: 'birthday - ARK 5th Anniversary（已废弃）', value: 'birthday', disabled: true },
      { label: 'ExtinctionChronicles - Extinction Chronicles（已废弃）', value: 'ExtinctionChronicles', disabled: true },
    ],
  },
]

export const initialLogs: LogLine[] = []

export const initialMods: ModItem[] = []

export const defaultConfig: ServerConfig = {
  ...inheritedIniDefaults,
  sessionName: '方舟进化 · 孤岛生存', serverPassword: '', spectatorPassword: '', adminPassword: '', gamePort: 7777,
  rconEnabled: true, rconPort: 32330, clusterId: 'Boat-ASA-Cluster', crossTransfer: true, maxPlayers: 30,
  pve: true, hardcore: false, disableFriendlyFire: false, disableFriendlyFirePvP: false, enablePvPGamma: true, allowHitMarkers: true,
  allowHideDamageSourceFromLogs: true, globalVoiceChat: false, proximityChat: false, preventSpawnAnimations: false,
  serverForceNoHud: false, showFloatingDamageText: false, showPlayerJoinNotifications: true,
  difficulty: 5, xpMultiplier: 1.5, tamingSpeed: 3, harvestAmount: 2, harvestHealthMultiplier: 1,
  playerDamageMultiplier: 1, playerResistanceMultiplier: 1, dinoDamageMultiplier: 1, dinoResistanceMultiplier: 1,
  tamedDinoDamageMultiplier: 1, tamedDinoResistanceMultiplier: 1, playerFoodDrainMultiplier: 1, playerWaterDrainMultiplier: 1,
  playerStaminaDrainMultiplier: 1, dinoFoodDrainMultiplier: 1, dinoStaminaDrainMultiplier: 1,
  dinoHealthRecoveryMultiplier: 1, oxygenSwimSpeedStatMultiplier: 1, playerHealthRecoveryMultiplier: 1,
  thirdPerson: true, crosshair: true, showMapPlayer: true, flyerCarry: true,
  autoRestart: true, restartTime: '04:00', saveInterval: 15, backupRetention: 7, autoUpdateServer: true, autoUpdateMods: true, restartOnCrash: true, saveOnStop: true,
  dayCycleSpeed: 1, dayTimeSpeed: 1, nightTimeSpeed: 1.5, resourceRespawn: 0.7,
  resourceNoReplenishRadiusPlayers: 1, resourceNoReplenishRadiusStructures: 1, dinoCount: 1, maxTamedDinos: 5000, destroyWildDinos: false,
  cropGrowthSpeedMultiplier: 1, cropDecaySpeedMultiplier: 1, supplyCrateLootQualityMultiplier: 1, fishingLootQualityMultiplier: 1,
  fuelConsumptionIntervalMultiplier: 1, clampItemSpoilingTimes: false, clampResourceHarvestDamage: false, randomSupplyCratePoints: false,
  itemStackSizeMultiplier: 1, itemStackOverrides: [], globalSpoilingTimeMultiplier: 1,
  globalItemDecompositionTimeMultiplier: 1, globalCorpseDecompositionTimeMultiplier: 1,
  matingInterval: 0.25, matingSpeedMultiplier: 1, eggHatchSpeed: 10, babyMatureSpeed: 20, cuddleInterval: 0.1, babyFoodConsumption: 0.5,
  layEggIntervalMultiplier: 1, babyCuddleGracePeriodMultiplier: 1, babyCuddleLoseImprintQualitySpeedMultiplier: 1,
  babyImprintingStatScaleMultiplier: 1, babyImprintAmountMultiplier: 1, allowAnyoneBabyImprintCuddle: false,
  disableImprintDinoBuff: false, preventMateBoost: false, poopIntervalMultiplier: 1, wildDinoFoodDrainMultiplier: 1,
  structureLimit: 10500, platformStructureMultiplier: 1.5, platformSaddleBuildAreaBoundsMultiplier: 1,
  structureResistanceMultiplier: 1, disablePlacementCollision: true,
  pveAllowStructuresAtSupplyDrops: false, enableExtraStructurePreventionVolumes: false,
  maxTribeSize: 8, tribeAlliances: true, pveStructureDecay: false,
  allowCaveBuildingPvE: false, allowCaveBuildingPvP: true, structureDamageRepairCooldown: 180,
  alwaysAllowStructurePickup: false, structurePickupTimeAfterPlacement: 30, structurePickupHoldDuration: 0.5,
  autoDestroyOldStructuresMultiplier: 1,
  fastDecayUnsnappedCoreStructures: false, limitGeneratorsNum: 3, limitGeneratorsRange: 15000,
  allowMultipleAttachedC4: false, forceAllStructureLocking: false, disableWirelessCrafting: false, wirelessCraftingRangeOverride: 3000,
  allowCryoFridgeOnSaddle: false, disableCryopodEnemyCheck: false, disableCryopodFridgeRequirement: false, disableCryopodCooldown: false,
  allowSpeedLeveling: false, allowFlyerSpeedLeveling: false, forceAllowCaveFlyers: false, allowFlyingStaminaRecovery: false, raidDinoFoodDrainMultiplier: 1,
  allowRaidDinoFeeding: false, maxPersonalTamedDinos: 0, maxTamedDinosSoftTameLimit: 5000,
  maxTamedDinosSoftTameLimitCountdown: 604800, destroyTamesOverSoftTameLimit: false, useDinoLevelUpAnimations: true,
  whitelist: false, exclusiveJoin: false, preventDownloadItems: false, preventDownloadDinos: false, preventDownloadSurvivors: false,
  preventUploadItems: false, preventUploadDinos: false, preventUploadSurvivors: false, noTributeDownloads: false,
  minimumDinoReuploadInterval: 0, tributeCharacterExpirationSeconds: 0, tributeDinoExpirationSeconds: 0, tributeItemExpirationSeconds: 0,
  maxTributeDinos: 20, maxTributeItems: 50,
  clusterDirOverride: 'ShooterGame/Saved/clusters', noTransferFromFiltering: true,
  enableIdlePlayerKick: false, kickIdlePlayersPeriod: 3600, enableDiseases: true, nonPermanentDiseases: false,
  tribeNameChangeCooldown: 15, maxAlliancesPerTribe: 0, maxTribesPerAlliance: 0,
  preventOfflinePvP: false, preventOfflinePvPInterval: 0, pveDinoDecay: true, pveDinoDecayPeriodMultiplier: 1, pvpDinoDecay: false,
  allowUnlimitedRespecs: false, craftingSkillBonusMultiplier: 1, craftXpMultiplier: 1,
  customRecipeEffectivenessMultiplier: 1, customRecipeSkillMultiplier: 1,
  genericXpMultiplier: 1, harvestXpMultiplier: 1, killXpMultiplier: 1, specialXpMultiplier: 1,
  hairGrowthSpeedMultiplier: 0, maxFallSpeedMultiplier: 1, disablePhotoMode: false, photoModeRangeLimit: 3000, showCreativeMode: false,
  processPriority: 'aboveNormal', cpuAffinity: '自动', memoryWarningGb: 24, useAllCores: true, noBattlEye: true,
  networkTickRate: 30, maxClientRate: 100000, rconBufferSize: 6000, compressBackups: true, snapshotBeforeRestart: true,
  preventHibernation: false, stasisKeepControllers: false, useStructureStasisGrid: true, alwaysTickDedicatedSkeletalMeshes: false,
  gbUsageToForceRestart: 35, serverPlatform: 'ALL', activeEvent: '', useDynamicConfig: false, customDynamicConfigUrl: '',
  noDinos: false, noWildBabies: false, disableCustomCosmetics: false, unstasisDinoObstructionCheck: false,
  useServerNetSpeedCheck: false, noSound: false, customLaunchArgs: '-culture=zh', altSaveDirectoryName: '',
  customServerSettings: '', customGameIniSettings: '', customEngineIniSettings: '',
  serverGameLog: true, serverGameLogIncludeTribe: true, adminLogging: true, chatLogging: true,
  logLevel: 'normal', rotateSizeMb: 100, logRetentionDays: 14, logPath: 'ShooterGame/Saved/Logs',
  crossArkAllowForeignDinoDownloads: false,
  limitBunkersPerTribe: true, limitBunkersPerTribeNum: 3, allowBunkersInPreventionZones: false,
  allowRidingDinosInsideBunkers: true, allowBunkerModulesAboveGround: false, allowDinoAIInsideBunkers: true,
  allowBunkerModulesInPreventionZones: false, minDistanceBetweenBunkers: 3000,
  enemyAccessBunkerHPThreshold: 0.25, bunkerUnderHPThresholdDmgMultiplier: 0.05,
}
