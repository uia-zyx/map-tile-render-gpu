# Картографические листы и история проверок

[На главную](../../../README.md)

Предыдущая серия верифицированных рендеров и тестовых снимков. Сведения о параметрах относятся только к указанным проверкам.

## Галерея картографических листов

Тульская область, реальные серверные рендеры текущей серии. Все двенадцать изображений имеют **2000 × 2000 px** и доступны прямо на странице. Нажмите на карту для открытия полного изображения. WebP сжат без потерь; оригинальные PNG с DPI и метаданными проекции доступны [в архиве проверочного прогона](https://github.com/uia-zyx/rust-map-studio/actions/runs/51765193657/artifacts/17843018514). [Манифест файлов и точных параметров](sheets/manifest.json).

Советский вариант использует фактическую разграфку Пулково 1942 / Гаусса — Крюгера (EPSG:28407), европейский и американский варианты здесь адаптированы к региону WGS 84 / UTM 37N (EPSG:32637). Это независимые гражданские оформления, не официальные листы картографических служб. В примере Тулы рельеф DEM пока не подключён.

### 1:25 000

<table>
<tr>
<td width="33%" valign="top"><a href="sheets/soviet-25000.webp"><img src="sheets/soviet-25000.webp" alt="Советский картографический лист Тулы 1:25000, 2000×2000" width="100%"></a><br><strong>Советский</strong><br>N-37-64-А-г · 97 DPI</td>
<td width="33%" valign="top"><a href="sheets/european-25000.webp"><img src="sheets/european-25000.webp" alt="Европейский картографический лист Тулы 1:25000, 2000×2000" width="100%"></a><br><strong>Европейский</strong><br>Метрический · 300 DPI</td>
<td width="33%" valign="top"><a href="sheets/american-25000.webp"><img src="sheets/american-25000.webp" alt="Американский картографический лист Тулы 1:25000, 2000×2000" width="100%"></a><br><strong>Американский</strong><br>7,5′ · 65 DPI</td>
</tr>
</table>

### 1:50 000

<table>
<tr>
<td width="33%" valign="top"><a href="sheets/soviet-50000.webp"><img src="sheets/soviet-50000.webp" alt="Советский картографический лист Тулы 1:50000, 2000×2000" width="100%"></a><br><strong>Советский</strong><br>N-37-64-А · 96 DPI</td>
<td width="33%" valign="top"><a href="sheets/european-50000.webp"><img src="sheets/european-50000.webp" alt="Европейский картографический лист Тулы 1:50000, 2000×2000" width="100%"></a><br><strong>Европейский</strong><br>Метрический · 300 DPI</td>
<td width="33%" valign="top"><a href="sheets/american-50000.webp"><img src="sheets/american-50000.webp" alt="Американский картографический лист Тулы 1:50000, 2000×2000" width="100%"></a><br><strong>Американский</strong><br>Метрический · 300 DPI</td>
</tr>
</table>

### 1:100 000

<table>
<tr>
<td width="33%" valign="top"><a href="sheets/soviet-100000.webp"><img src="sheets/soviet-100000.webp" alt="Советский картографический лист Тулы 1:100000, 2000×2000" width="100%"></a><br><strong>Советский</strong><br>N-37-64 · 97 DPI</td>
<td width="33%" valign="top"><a href="sheets/european-100000.webp"><img src="sheets/european-100000.webp" alt="Европейский картографический лист Тулы 1:100000, 2000×2000" width="100%"></a><br><strong>Европейский</strong><br>Метрический · 300 DPI</td>
<td width="33%" valign="top"><a href="sheets/american-100000.webp"><img src="sheets/american-100000.webp" alt="Американский картографический лист Тулы 1:100000, 2000×2000" width="100%"></a><br><strong>Американский</strong><br>30′×60′ · 64 DPI</td>
</tr>
</table>

### 1:200 000

<table>
<tr>
<td width="33%" valign="top"><a href="sheets/soviet-200000.webp"><img src="sheets/soviet-200000.webp" alt="Советский картографический лист Тулы 1:200000, 2000×2000" width="100%"></a><br><strong>Советский</strong><br>N-37-XIV · 96 DPI</td>
<td width="33%" valign="top"><a href="sheets/european-200000.webp"><img src="sheets/european-200000.webp" alt="Европейский картографический лист Тулы 1:200000, 2000×2000" width="100%"></a><br><strong>Европейский</strong><br>Метрический · 300 DPI</td>
<td width="33%" valign="top"><a href="sheets/american-200000.webp"><img src="sheets/american-200000.webp" alt="Американский картографический лист Тулы 1:200000, 2000×2000" width="100%"></a><br><strong>Американский</strong><br>Метрический · 300 DPI</td>
</tr>
</table>

Индексные листы сохраняют географические границы и физический масштаб; фактический DPI рассчитывается, если исходно выбранное разрешение недостаточно для запрошенного DPI. У произвольного метрического листа сохраняется выбранный DPI. Студия показывает эти параметры до экспорта.

## Единый WMS

<table>
<tr>
<td width="65%" valign="top"><a href="wms/gsk2011-wms-2000.webp"><img src="wms/gsk2011-wms-2000.webp" width="100%" alt="Обзор реального WMS 10000×10000, уменьшенный до 2000×2000"></a><br><strong>Одна область · один PNG</strong><br>Просмотр 2K из оригинала 10K.</td>
<td width="35%" valign="top"><a href="wms/gsk2011-native-detail.webp"><img src="wms/gsk2011-native-detail.webp" width="100%" alt="Фрагмент исходного WMS PNG в родном разрешении"></a><br><strong>Фрагмент оригинала</strong><br>Без масштабирования.</td>
</tr>
</table>

Реальный WMS-экспорт Тулы **10 000 × 10 000**, ГСК-2011 / Гаусса — Крюгера, зона 7 (EPSG:20907), отработал на CPU за 422,27 с в проверочном CI-прогоне. Для этого запроса использовано 1806 исходных тайлов z20, один ответ PNG 8 008 519 байт. Это измерение конкретной карты, не гарантия скорости на произвольном оборудовании. [Оригинал 10K и все листы](https://github.com/uia-zyx/rust-map-studio/actions/runs/51765193657/artifacts/17843018514).

В Studio: **Экспорт → WMS / XYZ** → выделить область → выбрать систему координат и зону → указать ширину/высоту → проверить план → скачать PNG. Сервер сам вычисляет координатные границы и порядок осей для WMS 1.1.1/1.3.0; пересечение несовместимой зоны отклоняется. Размер до 10K доступен только при подтверждённой сервером расширенной возможности, иначе действует безопасный прежний предел.

## Студия

<p align="center"><img src="ui/studio-workflow.gif" width="100%" alt="Последовательность шести реальных экранов редактора: стили, лист, расчёт, WMS, SVG и гид"></p>

Последовательность снята с работающей React Studio в Chromium, с настоящим Rust CPU-сервером и демонстрационными геоданными. Это анимированная подборка реальных состояний интерфейса, не запись действий пользователя. Скриншоты интерфейса используют тестовый набор слоёв; карты Тулы выше отрисованы на реальных региональных данных.

<table>
<tr>
<td width="50%" valign="top"><a href="ui/style-categories-desktop.webp"><img src="ui/style-categories-desktop.webp" width="100%" alt="Реальный редактор стилевых категорий"></a><br><strong>Стили без кода</strong><br>Категории заливки, фильтры, редактирование слоёв.</td>
<td width="50%" valign="top"><a href="ui/sheet-template-desktop.webp"><img src="ui/sheet-template-desktop.webp" width="100%" alt="Три формата картографического листа в студии"></a><br><strong>Картографический лист</strong><br>Три оформления и параметры экспорта.</td>
</tr>
<tr>
<td width="50%" valign="top"><a href="ui/sheet-plan-desktop.webp"><img src="ui/sheet-plan-desktop.webp" width="100%" alt="Подтверждённый сервером план картографического листа"></a><br><strong>Проверенный план листа</strong><br>Границы, CRS, фактическое разрешение и масштаб.</td>
<td width="50%" valign="top"><a href="ui/wms-projected-gsk2011-desktop.webp"><img src="ui/wms-projected-gsk2011-desktop.webp" width="100%" alt="Подтверждённая зона ГСК-2011 и вывод одного PNG"></a><br><strong>Один WMS PNG</strong><br>Проверенная зона, BBOX и скачивание.</td>
</tr>
<tr>
<td width="50%" valign="top"><a href="ui/vertex-editor-desktop.webp"><img src="ui/vertex-editor-desktop.webp" width="100%" alt="Модальный редактор SVG и инструменты вершин"></a><br><strong>Редактор SVG</strong><br>Редактирование формы, узлов и узоров.</td>
<td width="50%" valign="top"><a href="ui/guide-desktop.webp"><img src="ui/guide-desktop.webp" width="100%" alt="Встроенный интерактивный гид студии"></a><br><strong>Интерактивный гид</strong><br>Пошаговые инструкции и переходы к инструментам.</td>
</tr>
</table>

<table>
<tr>
<td width="50%" align="center"><a href="ui/sheet-template-mobile.webp"><img src="ui/sheet-template-mobile.webp" width="290" alt="Мобильная студия: выбор формата листа"></a><br><strong>Мобильный экран</strong></td>
<td width="50%" align="center"><a href="ui/sheet-gsk2011-index-mobile.webp"><img src="ui/sheet-gsk2011-index-mobile.webp" width="290" alt="Мобильная студия: серверный план индексного листа ГСК-2011"></a><br><strong>Индексный лист ГСК-2011</strong></td>
</tr>
</table>

[Реальные скриншоты проверки](https://github.com/uia-zyx/rust-map-studio/actions/runs/51772803058/artifacts/17842744087) · [манифест изображений](ui/manifest.json).

