export default {
 "Не настроено":"Not configured","запрошено":"requested","графический драйвер автоматически":"automatic graphics driver","драйвер авто":"auto driver",
 "Область рендера":"Render extent",
 "Тайлы XYZ":"XYZ tiles",
 "Весь экран · одним кадром":"Full viewport · one image",
 "Одно изображение видимой области без мозаики. После перемещения карты рассчитывается новый кадр; предыдущая работа отменяется. Размер зависит от лимита памяти и разрешения Blender.":"Render one image of the visible map instead of a mosaic. Moving the map cancels the previous render and computes a new frame. Size depends on memory and Blender resolution capacity.",
 "Blender · EPSG:3857 · один геопривязанный кадр карты. Рельеф и растровая подложка могут использовать более крупную сетку по площади.":"Blender · EPSG:3857 · one georeferenced map image. Terrain and imagery may use a coarser sampling grid across the larger area.",
 "Рендер всего экрана…":"Rendering viewport…",
 "Весь экран · готово":"Viewport · ready",
 "Ошибка кадра":"Frame error",
 "Кадр отменён":"Frame cancelled",
 "Весь экран":"Full viewport",

 '3D-сетка превышает доступный бюджет памяти.':'3D mesh exceeds the available memory budget.',
 'Превышен бюджет обработки пересечений объектов с рельефом.':'Terrain intersection work budget exceeded.',
 'Превышен бюджет работы растеризации 3D.':'3D rasterization work budget exceeded.',
 'Превышен бюджет вычисления освещения 3D.':'3D lighting work budget exceeded.',
 'Недостаточно памяти для всех физически моделируемых деревьев. Объекты не были скрыты; освободите память или выберите меньшую область.':'Insufficient memory for all physical tree instances. No objects were silently hidden; free memory or select a smaller area.', 'Размещение физических деревьев':'Physical tree placement', 'Недостаточно свободной памяти для построения 3D-сетки.':'Insufficient free memory to build the 3D mesh.',
 'Построение 3D-сетки':'3D mesh construction',
 'Растеризация 3D на CPU':'3D CPU rasterization',
 'Освещение 3D':'3D lighting',

 '3D PNG отрисовывает процессор. GPU-режим 2D не означает аппаратную отрисовку 3D.':'3D PNG runs on the CPU. GPU rendering in 2D does not imply hardware 3D rendering.',
 'Трассировка лучей выполняется на процессоре, не аппаратным RT.':'Ray tracing runs on the CPU, not hardware RT.',
 'Аппаратная отрисовка 3D через Vulkan.':'Hardware 3D rendering via Vulkan.',
 'Аппаратная отрисовка 3D через OpenGL.':'Hardware 3D rendering via OpenGL.',
 'Аппаратная отрисовка 3D через WGPU.':'Hardware 3D rendering via WGPU.',
 'Программная реализация Vulkan, не аппаратный GPU.':'Software Vulkan implementation, not hardware GPU.',
 'Программная реализация OpenGL, не аппаратный GPU.':'Software OpenGL implementation, not hardware GPU.',
 'Программная реализация WGPU, не аппаратный GPU.':'Software WGPU implementation, not hardware GPU.',

 'Шероховатость отражения воды':'Water reflection roughness','Сила волн (оптический рельеф)':'Wave strength (optical microrelief)','Блики Cycles зависят от положения солнца и камеры. Волны меняют нормали и отражение света, не высоты DEM и не контур берега. Нулевая сила волн оставляет гладкую воду.':'Cycles glints depend on the sun and camera positions. Waves change normals and light reflection, not DEM elevations or the shore outline. Zero wave strength keeps the water smooth.',
 'Ширина оптического мелководья, м':'Optical shallow-water width, m','Интенсивность оттенка мелководья':'Shallow-water tint intensity','В Blender береговой градиент зависит от расстояния до контура, не от измеренной глубины. Ноль отключает оттенок; CPU-градиент ограничен размером области рендера.':'In Blender the coastal gradient depends on distance from the outline, not measured depth. Zero disables the tint; the CPU gradient is limited by the render footprint.',
 'Редактор камеры и рендера':'Camera and render editor','Настройки рендера':'Rendering settings','Редактор 3D-слоя':'3D layer editor','Камера':'Camera','Съёмка':'Imaging','Подложка':'Imagery','Геометрия 3D':'3D geometry','Материалы':'Materials','Модели':'Models','Качество сглаживания':'Antialiasing quality','Высокое качество':'High quality','Подложка поверхности':'Surface imagery','Без снимка':'No imagery','Видимые растровые слои':'Visible raster layers','Непрозрачность подложки':'Imagery opacity','Смешивание подложки':'Imagery blending','Подложка сохраняет геопривязку. Сгенерированные здания и растительность остаются условными.':'Imagery retains georeferencing. Generated buildings and vegetation remain illustrative.','Чистый монохром':'Pure monochrome','Смазывание движения':'Motion blur','Направление вибрации':'Vibration direction'
,
 'Галерея примера 3D':'3D example gallery','Галерея ещё не создана. Запустите генерацию в examples/scene3d.':'Gallery not generated yet. Run the gallery task in examples/scene3d.','Загрузка галереи…':'Loading gallery…','Синтетические рендеры, не спутниковые снимки.':'Synthetic renders, not satellite imagery.','Скачать PNG':'Download PNG'

,'Условия атмосферы':'Atmospheric conditions','Интенсивность погоды':'Weather intensity','Сезон':'Season','Вариант погодной сцены':'Weather seed','Атмосферные эффекты и сезоны имитируются; осадки и облака не являются спутниковыми наблюдениями.':'Atmospheric effects and seasons are simulated; precipitation and clouds are not satellite observations.','Погодные данные':'Weather data','Open-Meteo: бесплатный API только для некоммерческого использования. Передаются координаты центра карты, округлённые до 0,01°.':'Open-Meteo free API is for non-commercial use only. Map center coordinates are sent rounded to 0.01°.', 'Получить погоду в центре карты':'Get weather at map center','Загрузка погоды…':'Loading weather…','Обновлять каждые 15 минут':'Refresh every 15 minutes','Облачность':'Cloud cover','Погода недоступна. Текущие ручные настройки сохранены.':'Weather unavailable. Manual settings preserved.','Ясно':'Clear','Облачно':'Cloudy','Туман':'Fog','Дождь':'Rain','Снег':'Snow','Весна':'Spring','Лето':'Summer','Осень':'Autumn','Зима':'Winter','Погода':'Weather'

,'Качество освещения':'Lighting quality','Стандартное':'Standard','Быстрое':'Fast','Сбалансированное':'Balanced','Рассеянный свет':'Ambient light','Интенсивность теней':'Shadow strength','Мягкость теней':'Shadow softness','Интерактивные тени и свет окружения. AO доступна в серверном PNG.':'Interactive shadows and ambient light. AO is available in server PNG.','Тени по геометрии, локальная AO и приближённый рассеянный свет; не трассировка глобального света.':'Geometry shadows, local AO and approximate ambient light; not global light tracing.'
, 'Live 3D: приближённая погода и сезон; AO только в PNG.':'Live 3D: illustrative weather and season; AO is PNG-only.'
, 'Опорная широта GSD (необязательно)':'Reference GSD latitude (optional)','Центр проекта':'Project center','Контраст':'Contrast','Экспозиция':'Exposure','Насыщенность':'Saturation','Синтетический рендер, не спутниковый снимок. Размер пикселя — наземный GSD на опорной широте; более мелкая выборка не создаёт новых исходных деталей.':'Synthetic render, not satellite imagery. Pixel size is ground GSD at the reference latitude; finer sampling does not create source detail.'
, 'Автоматическое':'Automatic','Производительность':'Performance'

,'Физическая ширина дорог':'Physical road width','Поле ширины дороги':'Road width field','Поле числа полос':'Lane count field','Поле класса дороги':'Road class field','Заданная ширина, м':'Fixed width, m','Ширина при отсутствии данных, м':'Fallback width, m','Оценка ширины полосы, м':'Estimated lane width, m','Дорожная разметка':'Road markings','Без разметки':'No markings','По явным тегам':'Explicit source tags','Условная по числу полос':'Illustrative from lane count','Разметка с уровня z':'Markings from zoom z','Условные автомобили на км (с z15)':'Illustrative vehicles per km (from z15)','Процедурные автомобили на геометрии дорог; это не наблюдаемый трафик. Ноль отключает модели.':'Procedural models placed on road geometry, not observed traffic. Zero disables vehicles.','Ширина берётся из заданного значения или тегов; при отсутствии данных используется оценка. Условная разметка не является наблюдаемой.':'Width uses an explicit value or source tags; missing values are estimated. Illustrative markings are not observed.'
, 'Проецировать снимок на крыши':'Project imagery onto roofs'

,'Детализация ограничена исходной выборкой или бюджетом':'Detail limited by source sampling or work budget','Фактический наземный шаг сенсора на опорной широте':'Actual ground sensor step at reference latitude','Декоративная геометрия упрощена в пределах бюджета; исходные контуры сохранены.':'Decorative geometry reduced to fit the budget; source footprints retained.','Адаптивная детализация':'Adaptive detail'
, 'Движок 3D PNG':'3D PNG engine','Растеризация':'Rasterization','Трассировка лучей · CPU':'Ray tracing · CPU','Экспериментальный CPU-режим. Может быть значительно медленнее; GPU PBR и экранные эффекты освещения недоступны.':'Experimental CPU mode. It can be much slower; GPU PBR and screen-space lighting effects are unavailable.','Трассировка лучей CPU: точные пересечения с геометрией, жёсткие тени и один зеркальный отскок. Экспериментально; аппаратный RT, полный PBR и GI не поддерживаются.':'CPU ray tracing: exact geometry intersections, hard shadows and one mirror bounce. Experimental; hardware RT, full PBR and GI are not supported.'
, 'Микрорельеф материалов':'Material micro-relief','Трассировка лучей CPU: PBR-текстуры, мягкие тени, шероховатые отражения и микрорельеф. Высота микрорельефа влияет на вид текстуры, а не на геометрию. Аппаратный RT и полный GI не поддерживаются.':'CPU ray tracing: PBR textures, soft shadows, rough reflections and micro-relief. Micro-relief affects texture appearance, not geometry. Hardware RT and full GI are not supported.','Экспериментальный CPU PBR-режим. Может быть значительно медленнее; отдельные эффекты GPU не поддерживаются.':'Experimental CPU PBR mode. It can be much slower; some GPU-specific effects are unavailable.'
}
