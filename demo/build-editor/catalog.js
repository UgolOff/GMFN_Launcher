'use strict';

const officialCategories = rows => rows.map(([id, name, children]) => ({
  id, name, children: children && officialCategories(children),
}));

const sourceCatalogs = {
  modrinth: {
    name: 'Modrinth',
    projectBase: 'https://modrinth.com/',
    projectPaths: { mod: 'mod', shader: 'shader', resourcepack: 'resourcepack', modpack: 'modpack' },
    categories: [
      ['library', 'Библиотеки'], ['optimization', 'Оптимизация'], ['utility', 'Удобство'],
      ['adventure', 'Приключения'], ['decoration', 'Декор'], ['worldgen', 'Генерация мира'],
      ['technology', 'Технологии'], ['food', 'Еда'], ['storage', 'Хранение'],
      ['game-mechanics', 'Игровые механики'], ['equipment', 'Снаряжение'], ['magic', 'Магия'],
      ['mobs', 'Мобы'], ['transportation', 'Транспорт'], ['economy', 'Экономика'],
      ['minigame', 'Мини-игры'], ['management', 'Управление'], ['social', 'Общение'], ['cursed', 'Странное'],
    ].map(([id, name]) => ({ id, name })),
  },
  curseforge: {
    name: 'CurseForge',
    projectBase: 'https://www.curseforge.com/minecraft/',
    projectPaths: { mod: 'mc-mods', shader: 'shaders', resourcepack: 'texture-packs', modpack: 'modpacks' },
    // Snapshot of https://api.curseforge.com/v1/categories?gameId=432&classId=6 (2026-12-11).
    categories: officialCategories([
      [421, 'API and Library'],
      [5191, 'Utility & QoL'],
      [6814, 'Performance'],
      [423, 'Map and Information'],
      [406, 'World Gen', [
        [407, 'Biomes'],
        [408, 'Ores and Resources'],
        [409, 'Structures'],
        [410, 'Dimensions'],
        [411, 'Mobs'],
      ]],
      [412, 'Technology', [
        [4843, 'Automation'],
        [413, 'Processing'],
        [414, 'Player Transport'],
        [415, 'Energy, Fluid, and Item Transport'],
        [416, 'Farming'],
        [417, 'Energy'],
        [418, 'Genetics'],
      ]],
      [422, 'Adventure and RPG'],
      [424, 'Cosmetic'],
      [434, 'Armor, Tools, and Weapons'],
      [436, 'Food'],
      [420, 'Storage'],
      [419, 'Magic'],
      [4558, 'Redstone'],
      [435, 'Server Utility'],
      [6821, 'Bug Fixes'],
      [426, 'Addons', [
        [6484, 'Create'],
        [4773, 'CraftTweaker'],
        [4545, 'Applied Energistics 2'],
        [4485, 'Blood Magic'],
        [432, 'Buildcraft'],
        [10754, "Farmer's Delight"],
        [433, 'Forestry'],
        [5232, 'Galacticraft'],
        [429, 'Industrial Craft'],
        [6954, 'Integrated Dynamics'],
        [5314, 'KubeJS'],
        [9049, 'Refined Storage'],
        [6145, 'Skyblock'],
        [430, 'Thaumcraft'],
        [427, 'Thermal Expansion'],
        [428, "Tinker's Construct"],
        [7669, 'Twilight Forest'],
      ]],
      [10775, 'Horror'],
      [4671, 'Twitch Integration'],
      [5299, 'Education'],
      [4906, 'MCreator'],
      [9026, 'CreativeMode'],
      [8937, 'ModJam 2025'],
      [425, 'Miscellaneous'],
    ]),
  },
};

const namedCategories = labels => Object.entries(labels).map(([id, name]) => ({ id, name }));

const categoryGroups = {
  modrinth: {
    mod: { Категории: sourceCatalogs.modrinth.categories },
    shader: {
      Стиль: namedCategories({ realistic: 'Реализм', 'semi-realistic': 'Полуреализм', 'vanilla-like': 'В стиле Vanilla', cartoon: 'Мультяшный', fantasy: 'Фэнтези', cursed: 'Странное' }),
      Нагрузка: namedCategories({ potato: 'Минимальная', low: 'Низкая', medium: 'Средняя', high: 'Высокая', screenshot: 'Для скриншотов' }),
      Эффекты: namedCategories({ atmosphere: 'Атмосфера', bloom: 'Свечение', 'colored-lighting': 'Цветной свет', reflections: 'Отражения', shadows: 'Тени', 'path-tracing': 'Трассировка лучей', foliage: 'Листва', pbr: 'PBR' }),
    },
    resourcepack: {
      Стиль: namedCategories({ 'vanilla-like': 'В стиле Vanilla', realistic: 'Реализм', simplistic: 'Минимализм', themed: 'Тематические', combat: 'Для PvP', tweaks: 'Небольшие изменения', decoration: 'Декор', modded: 'Для модов', utility: 'Удобство', cursed: 'Странное' }),
      Разрешение: namedCategories({ '8x-': '8× и ниже', '16x': '16×', '32x': '32×', '48x': '48×', '64x': '64×', '128x': '128×', '256x': '256×', '512x+': '512× и выше' }),
      Содержимое: namedCategories({ blocks: 'Блоки', items: 'Предметы', entities: 'Сущности', gui: 'Интерфейс', models: 'Модели', environment: 'Окружение', equipment: 'Снаряжение', audio: 'Звуки', fonts: 'Шрифты', locale: 'Переводы', 'core-shaders': 'Встроенные шейдеры' }),
    },
    modpack: {
      Категории: namedCategories({ adventure: 'Приключения', challenging: 'Сложные', combat: 'Сражения', 'kitchen-sink': 'Всё сразу', lightweight: 'Лёгкие', magic: 'Магия', multiplayer: 'Мультиплеер', optimization: 'Оптимизация', quests: 'Квесты', technology: 'Технологии' }),
    },
  },
  curseforge: {
    mod: { Категории: sourceCatalogs.curseforge.categories },
    // Official Minecraft categories by class: shaders (6552), textures (12), modpacks (4471).
    shader: { Стиль: officialCategories([
      [6553, 'Realistic'], [6554, 'Fantasy'], [6555, 'Vanilla'],
    ]) },
    resourcepack: {
      Разрешение: officialCategories([
        [393, '16x'], [394, '32x'], [395, '64x'], [396, '128x'], [397, '256x'], [398, '512x and Higher'],
      ]),
      Категории: officialCategories([
        [399, 'Steampunk'], [400, 'Photo Realistic'], [401, 'Modern'], [402, 'Medieval'], [403, 'Traditional'], [404, 'Animated'],
        [4465, 'Mod Support'], [5193, 'Data Packs'], [5244, 'Font Packs'], [8939, 'ModJam 2025'], [405, 'Miscellaneous'],
      ]),
    },
    modpack: { Категории: officialCategories([
      [4472, 'Tech'], [4473, 'Magic'], [4474, 'Sci-Fi'], [4475, 'Adventure and RPG'], [4476, 'Exploration'],
      [4477, 'Mini Game'], [4478, 'Quests'], [4479, 'Hardcore'], [4480, 'Map Based'], [4481, 'Small / Light'], [4482, 'Extra Large'],
      [4483, 'Combat / PvP'], [4484, 'Multiplayer'], [4487, 'FTB Official Pack'],
      [4736, 'Skyblock'], [5128, 'Vanilla+'], [7418, 'Horror'], [9243, 'Expert'], [10683, 'RLCraft'],
    ]) },
  },
};

// shortcut: Fixed project and version samples keep the standalone demo offline. Use live catalogs in the launcher.
// CurseForge mod files target Minecraft 1.21.4 with Fabric and are listed newest first.
const projects = [
  {
    slug: 'jade', title: 'Jade', author: 'Snownee', version: '17.2.2', date: '2025-02-03',
    description: 'Подсказки о блоках, мобах и содержимом контейнеров прямо под прицелом.',
    modrinth: { categories: ['utility'], downloads: 76_510_085 },
    curseforge: {
      categories: [423, 5191], downloads: 291_715_477,
      files: [
        { version: '17.2.2 (бета)', date: '2025-02-03' },
        { version: '17.2.1 (бета)', date: '2025-02-03' },
        { version: '17.2.0 (бета)', date: '2025-01-03' },
      ],
    },
  },
  {
    slug: 'sodium', title: 'Sodium', author: 'CaffeineMC', version: '0.6.13', date: '2025-04-04',
    description: 'Ускоряет отрисовку Minecraft, поднимает FPS и уменьшает подтормаживания.',
    modrinth: { categories: ['optimization'], downloads: 262_857_352 },
    curseforge: {
      categories: [6814], downloads: 170_303_048,
      files: [
        { version: '0.6.13', date: '2025-04-04' },
        { version: '0.6.10', date: '2025-02-26' },
        { version: '0.6.9', date: '2025-02-19' },
      ],
    },
  },
  {
    slug: 'terralith', title: 'Terralith', author: 'Stardust Labs', version: '2.5.8', date: '2025-01-15',
    description: 'Новые биомы, пещеры и формы рельефа на основе блоков Vanilla.',
    modrinth: { categories: ['worldgen'], downloads: 25_626_740 },
    curseforge: {
      categories: [406, 407, 409], downloads: 78_392_378,
      files: [
        { version: '2.5.8', date: '2025-01-15' },
        { version: '2.5.7', date: '2024-12-04' },
      ],
    },
  },
  {
    slug: 'iris', title: 'Iris Shaders', author: 'coderbot', version: '1.8.8', date: '2025-02-20',
    description: 'Поддержка шейдерпаков с динамическим светом и тенями. Работает вместе с Sodium.',
    modrinth: { categories: ['decoration', 'optimization'], downloads: 201_398_633 },
    curseforge: {
      slug: 'irisshaders', categories: [424, 425], downloads: 150_416_160,
      files: [
        { version: '1.8.8', date: '2025-02-20' },
        { version: '1.8.7', date: '2025-02-20' },
        { version: '1.8.5', date: '2024-12-27' },
      ],
    },
  },
  {
    slug: 'fabric-api', title: 'Fabric API', author: 'modmuss50', version: '0.119.4+1.21.4', date: '2025-08-08',
    description: 'Базовая библиотека Fabric, от которой зависят многие моды.',
    modrinth: { categories: ['library'], downloads: 299_291_157 },
    curseforge: {
      categories: [421], downloads: 169_000_000,
      files: [
        { version: '0.119.4+1.21.4', date: '2025-08-08' },
        { version: '0.119.3+1.21.4', date: '2025-05-31' },
        { version: '0.119.2+1.21.4', date: '2025-03-19' },
      ],
    },
  },
  {
    slug: 'mouse-tweaks', title: 'Mouse Tweaks', author: 'YaLTeR', version: '2.27', date: '2024-10-29',
    description: 'Перемещение стопок предметов в инвентаре перетаскиванием и колёсиком мыши.',
    modrinth: { categories: ['storage', 'utility'], downloads: 67_131_626 },
    curseforge: {
      categories: [5191, 420, 425], downloads: 492_123_954,
      files: [{ version: '2.27', date: '2024-10-29' }],
    },
  },
  {
    slug: 'appleskin', title: 'AppleSkin', author: 'squeek502', version: '3.0.6', date: '2024-11-01',
    description: 'Показывает сытость и питательность еды на игровой панели и в инвентаре.',
    modrinth: { categories: ['food', 'utility'], downloads: 102_651_191 },
    curseforge: {
      categories: [436, 423], downloads: 428_177_206,
      files: [{ version: '3.0.6 (бета)', date: '2024-11-01' }],
    },
  },
  {
    slug: 'cloth-config', title: 'Cloth Config API', author: 'shedaniel', version: '17.0.144', date: '2024-12-13',
    description: 'Библиотека для создания экранов настроек модов.',
    modrinth: { categories: ['library'], downloads: 193_146_669 },
    curseforge: {
      categories: [421], downloads: 393_196_644,
      files: [
        { version: '17.0.144', date: '2024-12-13' },
        { version: '17.0.142', date: '2024-12-06' },
      ],
    },
  },
  {
    slug: 'lithium', title: 'Lithium', author: 'CaffeineMC', version: '0.15.3', date: '2025-04-09',
    description: 'Оптимизирует симуляцию мира: физику, поведение мобов и обновления блоков.',
    modrinth: { categories: ['optimization'], downloads: 150_387_929 },
    curseforge: {
      categories: [6814], downloads: 105_667_370,
      files: [
        { version: '0.15.3', date: '2025-04-09' },
        { version: '0.15.2', date: '2025-04-06' },
        { version: '0.15.1', date: '2025-03-22' },
      ],
    },
  },
  {
    slug: 'techreborn', title: 'Tech Reborn', author: 'Tech Reborn', version: '5.12.9', date: '2026-01-21',
    description: 'Промышленные машины, генераторы, кабели и автоматизация производства.',
    modrinth: { categories: ['technology', 'storage', 'management'], downloads: 128_922 },
    curseforge: {
      categories: [412, 415, 417], downloads: 39_565_744,
      files: [
        { version: '5.12.9', date: '2025-06-18' },
        { version: '5.12.8', date: '2025-05-06' },
        { version: '5.12.7', date: '2025-04-14' },
      ],
    },
  },
  {
    slug: 'continuity', title: 'Continuity', author: 'PepperCode1', version: '3.0.0', date: '2024-12-27',
    description: 'Добавляет поддержку соединяющихся и светящихся текстур из ресурспаков.',
    modrinth: { categories: ['decoration', 'utility'], downloads: 82_635_347 },
    curseforge: {
      categories: [424, 421], downloads: 68_552_082,
      files: [{ version: '3.0.0+1.21.4', date: '2024-12-27' }],
    },
  },
  {
    slug: 'tectonic', title: 'Tectonic', author: 'Apollo', version: '2.4.3', date: '2025-02-17',
    description: 'Более высокие горы, глубокие долины и плавные переходы между зонами мира.',
    modrinth: { categories: ['worldgen', 'adventure'], downloads: 18_289_114 },
    curseforge: {
      categories: [406], downloads: 36_643_238,
      files: [
        { version: '2.4.3', date: '2025-02-17' },
        { version: '2.4.2', date: '2024-12-03' },
      ],
    },
  },
  {
    kind: 'shader', slug: 'complementary-reimagined', image: 'complementary-reimagined.webp',
    title: 'Complementary Shaders - Reimagined', author: 'EminGT', version: 'r5.10.1', date: '2026-12-03',
    description: 'Мягкий свет, выразительное небо и отражения с сохранением привычного вида Minecraft.',
    modrinth: { categories: ['colored-lighting', 'vanilla-like', 'atmosphere', 'bloom', 'cartoon', 'fantasy', 'foliage', 'high', 'low', 'medium', 'pbr', 'potato', 'reflections', 'shadows'], downloads: 75_596_163 },
    curseforge: { categories: [6555], downloads: 189_075_651, gameVersions: ['1.21.5', '1.21.1', '1.20.1'] },
  },
  {
    kind: 'shader', slug: 'complementary-unbound', image: 'complementary-unbound.webp',
    title: 'Complementary Shaders - Unbound', author: 'EminGT', version: 'r5.10.1', date: '2026-12-03',
    description: 'Более реалистичная графика с объёмными облаками, отражениями и цветным освещением.',
    modrinth: { categories: ['colored-lighting', 'fantasy', 'atmosphere', 'bloom', 'cartoon', 'foliage', 'high', 'low', 'medium', 'pbr', 'potato', 'reflections', 'semi-realistic', 'shadows'], downloads: 49_522_468 },
  },
  {
    kind: 'shader', slug: 'bliss-shader', image: 'bliss-shader.webp',
    title: 'Bliss Shaders', author: 'Xonk', version: '2.1.2', date: '2025-11-23',
    description: 'Фэнтезийное освещение с меняющейся атмосферой, туманом и гибкими настройками.',
    modrinth: { categories: ['atmosphere', 'fantasy', 'medium', 'bloom', 'colored-lighting', 'foliage', 'high', 'low', 'pbr', 'reflections', 'screenshot', 'semi-realistic', 'shadows'], downloads: 16_353_638 },
    curseforge: { categories: [6554], downloads: 33_735_815, gameVersions: ['1.21.5', '1.21.1', '1.20.1'] },
  },
  {
    kind: 'shader', slug: 'mellow', image: 'mellow.webp',
    title: 'Mellow', author: 'TheCMK', version: '3.5.1', date: '2026-12-11',
    description: 'Лёгкий шейдерпак с мягкими цветами и живописным освещением.',
    modrinth: { categories: ['atmosphere', 'fantasy', 'potato', 'bloom'], downloads: 8_662_465 },
  },
  {
    kind: 'shader', slug: 'super-duper-vanilla', image: 'super-duper-vanilla.webp',
    title: 'Super Duper Vanilla', author: 'Eldeston', version: '1.3.9.h2', date: '2026-12-08',
    description: 'Шейдерпак в стиле Vanilla с выразительным небом, отражениями и мягкими тенями.',
    modrinth: { categories: ['vanilla-like', 'low', 'pbr', 'bloom', 'foliage', 'reflections', 'shadows'], downloads: 8_591_100 },
    curseforge: { slug: 'super-duper-vanilla-shaders', categories: [6553, 6555], downloads: 17_870_370, gameVersions: ['1.21.5', '1.21.1', '1.20.1'] },
  },
  {
    kind: 'shader', slug: 'bsl-shaders', image: 'bsl-shaders.webp',
    title: 'BSL Shaders', author: 'CaptTatsu', version: '10.1.9', date: '2026-12-08',
    description: 'Яркие цвета, мягкое освещение, облака и отражения в настраиваемом шейдерпаке.',
    modrinth: { categories: ['bloom', 'cartoon', 'low', 'atmosphere', 'colored-lighting', 'foliage', 'pbr', 'reflections', 'shadows'], downloads: 33_036_799 },
    curseforge: { categories: [6554], downloads: 93_095_359, version: '10.1.1', date: '2026-02-07', gameVersions: ['1.21.5', '1.21.1', '1.20.1'] },
  },
  {
    kind: 'resourcepack', slug: 'fresh-animations', image: 'fresh-animations.webp',
    title: 'Fresh Animations', author: 'FreshLX', version: '1.11.2', date: '2026-11-01',
    description: 'Новые анимации мобов в духе трейлеров Minecraft. Для Fabric нужны EMF и ETF.',
    modrinth: { categories: ['entities', 'tweaks', 'vanilla-like', '16x', 'models', 'realistic'], downloads: 54_086_246 },
    curseforge: { categories: [404, 393, 401, 405], downloads: 107_468_261, gameVersions: ['1.21.5', '1.21.1', '1.20.1'] },
  },
  {
    kind: 'resourcepack', slug: 'bettervanillabuilding',
    title: 'BetterVanillaBuilding', author: 'stefanJ2', version: 'beta5', date: '2026-07-31',
    description: 'Новые текстуры для блоков и предметов с сохранением стиля Vanilla.',
    modrinth: { categories: ['16x', 'blocks', 'items', 'decoration', 'entities', 'environment', 'equipment', 'gui', 'models', 'tweaks', 'utility', 'vanilla-like'], downloads: 473_728 },
    curseforge: { categories: [393, 403], downloads: 3_886_495, gameVersions: ['1.21.5', '1.21.1', '1.20.1'] },
  },
  {
    kind: 'resourcepack', slug: 'faithful-32x',
    title: 'Faithful 32x', author: 'Faithful Resource Pack', version: '1.21.4-june-2026', date: '2026-06-19',
    description: 'Классические текстуры Minecraft в удвоенном разрешении 32×32.',
    modrinth: { categories: ['32x', 'vanilla-like', 'blocks', 'entities', 'environment', 'equipment', 'fonts', 'gui', 'items'], downloads: 5_534_516 },
  },
  {
    kind: 'modpack', slug: 'fabulously-optimized', image: 'fabulously-optimized.webp',
    title: 'Fabulously Optimized', author: 'robotkoer', version: '8.2.0', date: '2026-06-08', minecraft: '1.21.4', loader: 'Fabric',
    description: 'Производительность, шейдеры и привычные визуальные функции в лёгкой сборке.',
    modrinth: { categories: ['optimization', 'lightweight', 'multiplayer'], downloads: 19_990_872 },
    curseforge: { categories: [4481, 5128, 4476, 4484], downloads: 8_322_165 },
  },
  {
    kind: 'modpack', slug: 'adrenaline', image: 'adrenaline.webp',
    title: 'Adrenaline', author: 'devin', version: '1.32.0+1.21.4.fabric', date: '2025-10-19', minecraft: '1.21.4', loader: 'Fabric',
    description: 'Минимальная сборка для высокой частоты кадров и игры с обычной графикой Minecraft.',
    modrinth: { categories: ['optimization', 'lightweight', 'multiplayer'], downloads: 400_267 },
  },
  {
    kind: 'modpack', slug: 'all-the-mods-10',
    title: 'All the Mods 10 - ATM10', author: 'ATMTeam', version: '8.7', date: '2026-12-08', minecraft: '1.21.1', loader: 'NeoForge',
    description: 'Большая сборка с технологиями, магией, исследованием и цепочками квестов.',
    curseforge: { categories: [4482, 4472, 4473, 4478, 4476], downloads: 23_468_522 },
  },
  {
    kind: 'modpack', slug: 'better-mc-fabric-bmc3',
    title: 'Better MC [FABRIC] BMC3', author: 'LunaPixelStudios', version: 'v45', date: '2026-05-07', minecraft: '1.21.1', loader: 'Fabric',
    description: 'Приключенческая сборка с новыми биомами, подземельями и изменениями в духе Vanilla.',
    curseforge: { categories: [4475, 4476, 4483, 5128, 4484], downloads: 1_511_128 },
  },
];
