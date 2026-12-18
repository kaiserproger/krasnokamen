//! Settlement dialog text in English and Russian.
//!
//! The edge carries the client's `ClientInformation.language` into the core as
//! [`PlayerInput::SetLocale`](crate::boundary::PlayerInput::SetLocale); [`Lang`]
//! selects Russian for every `ru*` locale and English for everything else.
//! One table, one key per user-visible string: `fill` substitutes `{name}`
//! placeholders, so translated word order and punctuation stay in the table.
//!
//! Game data (item, blueprint, profession and settlement names, certificates'
//! missing-material descriptions) is never translated here.

/// Dialog language chosen from the client locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lang {
    En,
    Ru,
}

impl Lang {
    /// `ru`, `ru_ru`, `ru_RU` select Russian; any other or unknown locale is English.
    #[must_use]
    pub(crate) fn of(locale: Option<&str>) -> Self {
        match locale.and_then(|locale| locale.get(..2)) {
            Some(prefix) if prefix.eq_ignore_ascii_case("ru") => Self::Ru,
            _ => Self::En,
        }
    }
}
/// Short task-oriented guide, shared by the edge and settlement dialogs.
#[must_use]
pub fn guide(locale: Option<&str>) -> &'static str {
    text(Lang::of(locale), Key::Guide)
}

/// One-line login hint in the client's language.
#[must_use]
pub fn welcome(locale: Option<&str>) -> &'static str {
    text(Lang::of(locale), Key::Welcome)
}

/// Every user-visible settlement dialog string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Close,
    Back,
    ViewOnly,
    Denied,
    Mine,
    NoRoles,
    Founder,
    Manager,
    CoOwner,
    Member,
    YourRole,
    Contribution,
    Managers,
    ManagementPolicy,
    Invite,
    InviteTarget,
    Invitation,
    PendingGrant,
    ActiveGrant,
    Demote,
    AcceptInvite,
    Decline,
    Leave,
    InviteReceived,
    InviteSent,
    Accepted,
    Declined,
    Left,
    Revoked,
    AccessWithdrawn,
    Demoted,
    NowMember,
    GrantDenied,
    PlayerNotHere,
    AmbiguousPlayer,
    AlreadyInvited,
    GrantGone,
    ManagersFull,
    PositionUnknown,
    NoSettlement,
    AdmissionUnavailable,
    Pages,
    SettlementGone,

    KindHouse,
    KindStorage,
    KindMine,
    KindLumberCamp,
    KindBarracks,
    KindWall,
    KindTower,
    KindGate,
    KindWorkshop,
    CategoryHousing,
    CategoryStorage,
    CategoryProduction,
    CategoryMilitary,
    CategoryFortification,

    TitleSettlement,
    Autonomous,
    Buildings,
    ResidentsJobs,
    Projects,
    ProductionOrders,
    Army,

    MaxLevel,
    ReadyFor,
    More,
    CertifyNew,

    TitleCertify,
    Certify,
    CheckHere,
    InspectHelp,
    InspectOpenAir,
    InspectNotEnclosed,
    InspectTooLarge,
    InspectUnloaded,
    InspectNoFloor,
    InspectNoWorkPoint,
    InspectNoWall,
    InspectNoGate,
    InspectOccupied,
    LabelKind,
    ChooseKind,
    Certified,
    CannotCertify,
    BuildingGone,
    Upgraded,
    CannotUpgrade,

    JobCancelled,
    JobDone,
    JobPaused,
    JobWaiting,
    JobWorking,
    OrderRow,
    Resume,
    Pause,
    Cancel,
    NewOrder,
    NoStation,
    StationRow,
    ChooseStation,
    WhereWork,
    StationGone,
    NoFreeResident,
    TitleNewOrder,
    PickProduct,
    RecipeFacts,
    ExactComponents,
    Quantity,
    Resident,
    FailureBusy,
    FailureNotFound,
    FailureForbidden,
    FailureBlocked,
    FailureUnloaded,
    FailureOther,
    OrderIncomplete,
    WorkshopGone,
    WrongStation,
    NoStand,
    OrderStarted,
    OrderGone,
    OrderUpdated,
    AutoCraft,
    OrderPlanned,
    JobAwaitingStep,
    AutoUnknownRecipe,
    AutoMissing,
    AutoCycle,
    AutoTool,
    AutoStation,
    AutoTooLarge,
    AutoExists,

    NoSoldiers,
    Recruit,
    FollowMe,
    GuardHere,
    Patrol,
    Return,
    Dismiss,
    FollowMeAll,
    GuardHereAll,
    PatrolAll,
    ReturnAll,
    TitleArmy,
    TitleSoldier,
    SoldierButton,
    Recruited,
    Dismissed,
    SoldierGone,
    ChooseOrder,
    Ordered,

    OrderBlueprint,
    ChooseBlueprint,
    PendingOrder,
    PendingBusy,
    PendingMaterials,
    PendingSite,
    PendingExpansion,
    CancelPending,
    PendingCancelled,
    Status,

    SettingsBody,
    RadiusUnloaded,
    RadiusUncertain,
    RadiusLimit,
    RadiusClaimed,
    RadiusNoLot,
    RadiusScouting,
    RadiusOffer,
    RadiusChecking,
    RadiusExpand,
    Rename,
    TitleSettings,
    NewName,
    EnterName,
    Renamed,

    Map,
    MapTerritory,
    MapOutside,
    MapYou,
    MapYouAt,
    MapSiteAt,
    MapBuilding,
    MapWorkshops,
    MapUnpavedRoad,
    MapUnpavedRoads,
    MapPavedRoad,
    MapPavedRoads,
    MapLampSite,
    MapLampSites,
    MapScale,
    MapEmpty,
    Settlement,
    NextStep,
    Help,
    CivilHelp,
    HubBody,
    ClaimReview,
    ClaimPolicy,
    Certificate,
    CertificateCheck,
    ConstructionUpgrade,
    CertificatePolicy,
    RequestPolicy,
    StateChanged,
    SupplyCauseUnavailable,
    SourceMaterialHint,
    NoBlueprintUpgrade,
    GuideClaim,
    GuideRecruit,
    GuideArmour,
    GuideWeapons,
    GuideHousing,
    GuideBattle,
    GuideSupply,
    GuideConstruction,
    MaterialsEstimate,
    MaterialStock,
    HomeMap,
    WorkMap,
    EmptyBuildings,
    EmptyStorage,
    NeedStorage,
    StorageFirst,
    AfterCertified,
    CharterStart,
    CharterTalk,
    CharterApproach,
    CharterProtected,
    CharterUnavailable,
    CharterBusy,
    CharterExpired,
    CharterClosed,
    CharterTerms,
    CharterColonist,
    CharterPorter,
    CharterLead,
    CharterColonistTerms,
    CharterDismiss,
    CharterDismissed,
    CharterPlotKept,
    CharterLoad,
    CharterLoaded,
    CharterLoadHint,
    CharterUnload,
    CharterUnloaded,
    CharterUnloadHint,
    CharterSupply,
    CharterSupplyHint,
    CharterRecall,
    CharterRecallHint,
    CharterReturning,
    CharterSupplied,
    CharterCargoChanged,
    CharterInvalidCargo,
    CharterNoSpace,
    CharterPartyLost,
    CharterOffer,
    CharterLandInvalid,
    CharterTaken,
    CharterIdLimit,
    CharterOutsidePlot,
    CharterRepaired,
    CharterChecked,
    CharterNoRoom,
    CharterNotReady,
    CharterNoPlayer,
    CharterWrongWorld,
    CharterInUse,
    CharterCancelled,
    CharterBlocked,
    CharterNoAdult,
    CharterStandHere,
    CharterHireLocal,
    CharterNoType,
    CharterInspect,
    CharterUnknown,
    CharterBuild,
    CharterLost,
    CharterRepair,
    Guide,
    Welcome,
    ConstructionStarted,
    OrderAccepted,
    StockForOrder,
    MissingMaterials,
    MoreMaterialKinds,
    PendingReady,
}

/// English and Russian text for one key.
const fn pair(key: Key) -> (&'static str, &'static str) {
    match key {
        Key::Settlement => ("Management", "Управление"),
        Key::NextStep => ("Next step", "Следующий шаг"),
        Key::Help => ("Help", "Помощь"),
        Key::MaterialsEstimate => ("Materials estimate", "Оценка материалов"),
        Key::MaterialStock => (
            " ×{count} · in storage {stock}\n",
            " ×{count} · на складе {stock}\n",
        ),
        Key::HomeMap => ("Home / bed on map", "Дом / кровать на карте"),
        Key::WorkMap => ("Workplace on map", "Место работы на карте"),
        Key::EmptyBuildings => (
            "No buildings here yet. Order a new one in Construction, or Certify one you built.",
            "Здесь зданий пока нет. Построить новое — «Строительство»; засчитать своё — «Сертифицировать».",
        ),
        Key::EmptyStorage => (
            "Bring materials: Shift-click your own stack.",
            "Принесите материалы: Shift+клик по своему стаку.",
        ),
        Key::NeedStorage => (
            "First, storage: certify a building with a chest, then stock it.",
            "Сначала нужен склад: сертифицируйте постройку с сундуком, затем принесите материалы.",
        ),
        Key::StorageFirst => ("Next: storage needed", "Дальше: нужен склад"),
        Key::AfterCertified => (
            "Next: assign residents, or build the next level and recheck its certificate.",
            "Дальше: назначьте жителей или достройте следующий уровень и проверьте сертификат.",
        ),
        Key::Welcome => (
            "Settlements: /settlement guide",
            "Поселения: /settlement guide",
        ),
        Key::CharterStart => (
            "Sneak and right-click a free village adult to invite a colonist or hire a supply porter. Or start with land: /settlement charter buy <name>. Radius 24; the 16 emerald fee is non-refundable. Inside your house use /settlement charter house.",
            "Присядьте и нажмите ПКМ по свободному взрослому жителю деревни: предложите переезд или работу носильщиком. Или начните с земли: /settlement charter buy <имя>. Радиус 24, сбор 16 изумрудов без возврата. В доме: /settlement charter house.",
        ),
        Key::CharterTalk => ("Personal contract", "Личный договор"),
        Key::CharterApproach => (
            "Come closer and speak face to face. Close any trading window first.",
            "Подойдите ближе и поговорите лицом к лицу. Сначала закройте окно торговли.",
        ),
        Key::CharterProtected => (
            "You cannot interact with this resident in a protected area.",
            "Здесь охраняемая территория. У вас нет разрешения на взаимодействие с этим жителем.",
        ),
        Key::CharterUnavailable => (
            "This resident is unavailable. Only a free, awake adult without a family, a job or another contract can leave. No charge.",
            "Житель недоступен. Уйти может только бодрствующий взрослый без семьи, работы и других обязательств. Платы не было.",
        ),
        Key::CharterBusy => (
            "You already have a plot or a contract. See /settlement charter. No charge.",
            "У вас уже есть участок или договор. Проверьте /settlement charter. Платы не было.",
        ),
        Key::CharterExpired => (
            "The offer is no longer current. Speak to the resident again.",
            "Предложение устарело. Поговорите с жителем ещё раз.",
        ),
        Key::CharterClosed => ("No changes.", "Без изменений."),
        Key::CharterTerms => (
            "If I agree, I leave this village and follow you. Pay me 8 emeralds once, no refunds. A colonist settles in your new house (land costs another 16). A porter carries one stack for you or delivers it to a soldier you command. One contract at a time. 50% chance; refusal is free. The same decision applies to both jobs for one game minute.",
            "Если соглашусь, уйду из деревни и пойду за вами. Плата один раз, 8 изумрудов без возврата. Колонист поселится в новом доме (земля — ещё 16). Носильщик несёт одну стопку для вас или доставит её солдату под вашим командованием. Один договор за раз. Шанс 50%, отказ бесплатный. Решение общее для обеих работ на минуту игрового времени.",
        ),
        Key::CharterColonist => ("Invite colonist", "Позвать колонистом"),
        Key::CharterPorter => ("Hire supply porter", "Нанять носильщиком"),
        Key::CharterLead => (
            "Your colonist follows you. Buy land for 16: /settlement charter buy <name>. To dismiss without a refund, sneak and right-click the colonist or use /settlement charter cancel.",
            "Колонист идёт за вами. Купите землю за 16: /settlement charter buy <имя>. Для увольнения без возврата платы присядьте и нажмите ПКМ по колонисту или введите /settlement charter cancel.",
        ),
        Key::CharterColonistTerms => (
            "Until the village is founded, dismiss the colonist by sneaking and right-clicking or with /settlement charter cancel. No refund. You keep any paid plot and house registration.",
            "До основания деревни колониста можно уволить: присядьте и нажмите ПКМ по нему или введите /settlement charter cancel. Плата не возвращается. Купленный участок и регистрация дома сохраняются.",
        ),
        Key::CharterDismiss => ("Dismiss without refund", "Уволить без возврата"),
        Key::CharterDismissed => (
            "Contract ended. The resident keeps their pay and belongings.",
            "Договор расторгнут. Плата и вещи остались у жителя.",
        ),
        Key::CharterPlotKept => (
            "You still own the plot and any house registration. Using /settlement charter cancel again will release the plot.",
            "Участок и регистрация дома, если дом уже проверен, сохранены. Повторная команда /settlement charter cancel освободит участок.",
        ),
        Key::CharterLoad => ("Hand over stack", "Передать стопку"),
        Key::CharterLoaded => (
            "Loaded. Your porter follows you. Sneak and right-click to collect, or select a soldier in /settlement menu army to send supplies.",
            "Груз принят. Носильщик идёт за вами. Заберите груз (присесть + ПКМ) или выберите солдата в /settlement menu army и отправьте припасы.",
        ),
        Key::CharterLoadHint => (
            "Personal party: your porter follows you. Hold supplies and sneak-right-click to hand over one stack. Dismissal does not refund pay.",
            "Личный отряд: носильщик идёт за вами. Возьмите припасы в руку, присядьте и нажмите ПКМ, чтобы передать стопку. Увольнение без возврата платы.",
        ),
        Key::CharterUnload => ("Collect shipment", "Забрать груз"),
        Key::CharterUnloaded => (
            "Shipment returned to your inventory.",
            "Груз возвращён в ваш инвентарь.",
        ),
        Key::CharterUnloadHint => (
            "Your porter is carrying supplies. Sneak and right-click to collect them before dismissal. To deliver to a soldier, use /settlement menu army.",
            "Носильщик несёт припасы. Перед увольнением заберите груз: присесть + ПКМ. Для доставки солдату: /settlement menu army.",
        ),
        Key::CharterSupply => ("Send supplies", "Отправить припасы"),
        Key::CharterSupplyHint => (
            "Your porter will follow this soldier and hand over the stack. No extra pay.",
            "Носильщик пойдёт за этим солдатом и передаст ему стопку. Доплачивать не нужно.",
        ),
        Key::CharterRecall => ("Recall porter", "Отозвать носильщика"),
        Key::CharterRecallHint => (
            "Your porter is bringing this soldier supplies. Recall to keep the shipment.",
            "Ваш носильщик несёт припасы этому солдату. Отзовите его, чтобы сохранить груз.",
        ),
        Key::CharterReturning => (
            "Delivery cancelled. Your porter is returning to you with the shipment. Sneak and right-click to collect.",
            "Доставка отменена. Носильщик возвращается к вам с грузом. Чтобы забрать его, присядьте и нажмите ПКМ.",
        ),
        Key::CharterSupplied => (
            "The soldier received your supplies. Your porter is returning to you.",
            "Солдат получил припасы. Носильщик возвращается к вам.",
        ),
        Key::CharterCargoChanged => (
            "Cannot transfer this shipment. Check the supplies.",
            "Нельзя передать груз. Проверьте припасы.",
        ),
        Key::CharterInvalidCargo => (
            "A porter can only carry a valid stack of up to 64 items. Nothing moved.",
            "Носильщик принимает только допустимую стопку до 64 предметов. Ничего не передано.",
        ),
        Key::CharterNoSpace => (
            "Not enough room for the entire shipment. Nothing moved.",
            "Не хватает места на весь груз. Ничего не передано.",
        ),
        Key::CharterPartyLost => (
            "Your travelling companion is no longer available. The contract has ended.",
            "Спутник выбыл. Договор расторгнут.",
        ),
        Key::CharterOffer => (
            "Stand near a free adult: /settlement charter hire [UUID] (8 emeralds). No local adults? /settlement charter outside (16). Each offer has a 50% chance of acceptance. A refusal costs nothing.",
            "Рядом со свободным взрослым: /settlement charter hire [UUID] (8 изумрудов). Нет местных — /settlement charter outside (16). Шанс согласия 50%, отказ бесплатный.",
        ),
        Key::CharterLandInvalid => (
            "The plot crosses the world boundary.",
            "Участок вне границ мира.",
        ),
        Key::CharterTaken => (
            "The name or plot is taken. Check your application: /settlement charter.",
            "Имя или участок заняты. Проверьте вашу заявку: /settlement charter.",
        ),
        Key::CharterIdLimit => (
            "No more settlement IDs available.",
            "Невозможно выдать номер поселения.",
        ),
        Key::CharterOutsidePlot => (
            "The entire house must fit inside your plot.",
            "Дом должен целиком находиться на вашем участке.",
        ),
        Key::CharterRepaired => (
            "House checked. The colonist is on the way. No further payment is needed.",
            "Дом проверен. Колонист идёт сюда, повторно платить не надо.",
        ),
        Key::CharterChecked => ("House checked.", "Дом проверен."),
        Key::CharterNoRoom => (
            "Leave a clear standing spot for the resident inside the house.",
            "В доме нужно свободное место для жителя.",
        ),
        Key::CharterNotReady => ("House not ready", "Дом не готов"),
        Key::CharterNoPlayer => (
            "You must be here in person, alive and not spectating.",
            "Нужен живой игрок на месте, не наблюдатель.",
        ),
        Key::CharterWrongWorld => (
            "Found a residential settlement in the Overworld.",
            "Поселение с жилым домом можно основать в обычном мире.",
        ),
        Key::CharterInUse => (
            "A colonist is already on the way. Check the house: /settlement charter house.",
            "Колонист уже в пути. Проверьте дом: /settlement charter house.",
        ),
        Key::CharterCancelled => (
            "Plot released. The fee is not refunded.",
            "Участок освобождён, сбор не возвращается.",
        ),
        Key::CharterBlocked => (
            "No route to the house. Keep the route loaded and clear a path. No charge.",
            "Не удалось найти путь в дом. Загрузите дорогу и освободите проход. Платы не было.",
        ),
        Key::CharterNoAdult => (
            "No free adult within 8 blocks outside the new house. Families stay together.",
            "В радиусе 8 блоков нет свободного взрослого вне будущего дома. Семьи не разделяются.",
        ),
        Key::CharterStandHere => (
            "Invite an outside colonist from your plot.",
            "Пригласите колониста со своего участка.",
        ),
        Key::CharterHireLocal => (
            "A free adult is on your plot. Use /settlement charter hire.",
            "На участке есть свободный взрослый. Предложите ему /settlement charter hire.",
        ),
        Key::CharterNoType => (
            "Missing villager type in the registry.",
            "Нет типа жителя в реестре.",
        ),
        Key::CharterInspect => (
            "Stand inside your house first: /settlement charter house.",
            "Сначала встаньте в доме: /settlement charter house.",
        ),
        Key::CharterUnknown => ("location unknown", "место неизвестно"),
        Key::CharterBuild => (
            "Build a house with a door, roof and bed. Go inside and use /settlement charter house.",
            "Постройте дом с дверью, крышей и кроватью и встаньте внутри: /settlement charter house.",
        ),
        Key::CharterLost => (
            "Your colonist is no longer available. The plot is still yours. Recruit another resident.",
            "Колонист выбыл. Земля осталась за вами, можно предложить переезд другому жителю.",
        ),
        Key::CharterRepair => (
            "Repair the house. Your colonist will wait.",
            "Почините дом, колонист подождёт.",
        ),
        Key::Guide => (
            "1. Found a town: /settlement charter for land, a house and a colonist, or /settlement create Oak for an instant town. Open /settlement to manage it or invite a player.\n2. First, storage: stock your starter chest if a safe spot was found, or place and certify storage. Each concurrent town can receive a chest; removing towns does not renew grants. Shift-click stacks in Storage.\n3. Construction: choose a blueprint, review materials and order. Put missing materials in storage.\n4. Built it yourself? Stand inside, choose its type and Check here. Read every requirement and fix the crosses; Certify when ready. No corner marks needed.\n5. Residents and jobs: place beds and workstations; assign residents to certified workplaces.\n6. Check Construction for progress, Storage for supplies and Map for locations. Back returns to your previous screen.",
            "1. Основание: /settlement charter — купить участок, построить дом и нанять жителя. Сразу создать деревню: /settlement create Oak. Управление и приглашения: /settlement.\n2. Сначала склад: наполните стартовый сундук, если нашлось безопасное место, или поставьте и сертифицируйте свой склад. Каждое одновременное поселение может получить сундук; удаление поселений не возобновляет выдачу. Перенос стаков — Shift+клик.\n3. Строительство: выберите чертёж, проверьте материалы и закажите. Недостающее принесите на склад.\n4. Построили сами? Встаньте внутри, выберите тип и нажмите «Проверить здесь». Исправьте пункты с ✘ и сертифицируйте готовое здание. Углы отмечать не нужно.\n5. Жители и работа: поставьте кровати и рабочие блоки; назначьте жителей в засчитанные мастерские.\n6. Ход работ — в «Строительстве», материалы — в «Складе», расположение — на «Карте». «Назад» вернёт на предыдущий экран.",
        ),
        Key::ConstructionStarted => (
            "Construction started: {blueprint}.",
            "Строительство начато: {blueprint}.",
        ),
        Key::OrderAccepted => ("Order accepted: {blueprint}.", "Заказ принят: {blueprint}."),
        Key::StockForOrder => (
            "Put missing materials in Storage; follow progress in Construction.",
            "Положите недостающие материалы на склад; ход работ смотрите в «Строительстве».",
        ),
        Key::MissingMaterials => ("Missing:", "Не хватает:"),
        Key::MoreMaterialKinds => ("and {n} more item kinds", "и ещё {n} {kind}"),
        Key::PendingReady => ("ready to start", "готов к началу работ"),
        Key::GuideClaim => (
            "Find the village bell → right-click → Claim charter. This is your management entrance.",
            "Найдите колокол деревни → ПКМ → «Принять грамоту». Это вход в управление.",
        ),
        Key::GuideRecruit => (
            "Open Army for recruitment. Need barracks capacity? Open Construction → Barracks.",
            "Откройте «Армия» для найма. Не хватает мест? «Строительство» → «Казарма».",
        ),
        Key::GuideArmour => (
            "The feudal preparation step is Armour: supply real armour through Storage, then issue it to the selected recruit when supported by Army.",
            "Шаг подготовки — «Одеть»: внесите настоящую броню на склад, затем выдайте выбранному новобранцу через доступные действия армии.",
        ),
        Key::GuideWeapons => (
            "Weapons: sword / spear / bow / crossbow. Archers need real arrows; a spear is two-handed. Use Army's supported controls.",
            "Оружие: меч / копьё / лук / арбалет. Лучникам нужны настоящие стрелы; копьё двуручное. Доступные действия — в «Армия».",
        ),
        Key::GuideHousing => (
            "Military housing is an actual free barracks bed, not just reserved capacity. Complete preparation before battle.",
            "Военное жильё — настоящая свободная койка в казарме, а не только место в лимите. Завершите подготовку до боя.",
        ),
        Key::GuideBattle => (
            "Battle preparation: formation → advance / hold / retreat. A window ending is not victory; peace or surrender records the outcome.",
            "В бою: строй → наступать / держать / отступить. Конец окна — не победа; мир или капитуляция записывают исход.",
        ),
        Key::GuideSupply => (
            "Supply voluntarily through Storage. Shift-click your own stack to deposit. Victory grants no right to break or loot others' property.",
            "Снабжение — добровольно через склад. Shift+клик по своему стаку вносит его. Победа не даёт права ломать и грабить чужое.",
        ),
        Key::GuideConstruction => (
            "Building → Order construction: builders fetch materials and place blocks. Construction shows shortages and progress. Recheck certificate only checks blocks already built.",
            "Здание → «Заказать строительство»: строители носят материалы и ставят блоки. «Строительство» показывает нехватку и прогресс. Сертификат проверяет уже построенное.",
        ),
        Key::CivilHelp => (
            "Management: Map, Buildings, Residents and Resources above; Production and Construction below. Click an icon for its labelled page. Back returns without cancelling work.",
            "Управление: вверху Карта, Постройки, Жители и Ресурсы; ниже Производство и Строительство. Клик открывает подписанную страницу. Назад не отменяет работу.",
        ),
        Key::HubBody => (
            "{owner}\nOpen Army to recruit, equip and house soldiers.",
            "{owner}\nНажмите «Армия», чтобы нанять, одеть и поселить солдат",
        ),
        Key::ClaimReview => ("Claim charter", "Принять грамоту"),
        Key::ClaimPolicy => (
            "Claim {name}? You must stand inside this autonomous settlement. Claiming makes you its holder; opening this page changes nothing.",
            "Принять грамоту {name}? Нужно стоять внутри этого автономного поселения. Вы станете его владельцем; открытие этой страницы ничего не меняет.",
        ),
        Key::Certificate => (
            "Recheck certificate L{level}",
            "Проверить сертификат L{level}",
        ),
        Key::CertificateCheck => ("Certificate check", "Проверка сертификата"),
        Key::ConstructionUpgrade => ("Order construction L{level}", "Заказать стройку L{level}"),
        Key::CertificatePolicy => (
            "Checks the building you already built. Nothing is constructed.",
            "Проверка уже построенного: ничего не строится.",
        ),
        Key::RequestPolicy => (
            "Builders will construct the building using storage materials. No blocks are placed or stock debited until the order starts.",
            "Строители построят здание из материалов склада. Блоки не ставятся и склад не списывается, пока заказ не начнётся.",
        ),
        Key::StateChanged => (
            "The target or queued order changed. Review the current state before confirming again.",
            "Цель или очередь изменились. Проверьте текущее состояние перед новым подтверждением.",
        ),
        Key::SupplyCauseUnavailable => (
            "Cause unknown; check storage.",
            "Причина не определена; проверьте склад.",
        ),
        Key::SourceMaterialHint => (
            "Native production input, for example:",
            "Материал для производства, например:",
        ),
        Key::NoBlueprintUpgrade => (
            "No blueprint upgrade; build manually and recheck.",
            "Нет улучшения по чертежу; постройте вручную и проверьте сертификат.",
        ),
        Key::Close => ("Close", "Закрыть"),
        Key::Back => ("Back", "Назад"),
        Key::ViewOnly => ("View only.", "Только просмотр."),
        Key::Denied => (
            "Only the owner, a manager or an operator can change this settlement.",
            "Менять это поселение могут владелец, управляющие и операторы.",
        ),
        Key::Mine => ("My villages", "Мои деревни"),
        Key::NoRoles => (
            "No memberships or invitations.",
            "Нет своих деревень или приглашений.",
        ),
        Key::Founder => ("Founder", "Основатель"),
        Key::Manager => ("Manager", "Управляющий"),
        Key::CoOwner => ("Co-owner", "Совладелец"),
        Key::Member => ("Member", "Участник"),
        Key::YourRole => ("Your role: {role}.", "Ваша роль: {role}."),
        Key::Contribution => (
            "Deposit only: shift-click your items or place a held stack on the storage grid.",
            "Только вклад: Shift+клик по своему предмету или положите стак с курсора на склад.",
        ),
        Key::Managers => ("Village roles", "Роли в деревне"),
        Key::ManagementPolicy => (
            "Members can deposit items. Managers run the village and use storage. Co-owners also invite and remove members and managers. Only the founder can change co-owners or demote. Select a name to revoke.",
            "Участники пополняют склад. Управляющие ведут хозяйство и пользуются складом. Совладельцы также приглашают и снимают участников и управляющих. Только основатель меняет совладельцев и понижает роли. Нажмите на имя для отзыва.",
        ),
        Key::Invite => ("Invite: {role}", "Позвать: {role}"),
        Key::InviteTarget => (
            "Online player here (name or UUID)",
            "Игрок в этом измерении (ник или UUID)",
        ),
        Key::Invitation => ("Invitation", "Приглашение"),
        Key::PendingGrant => (
            "{player} · invited: {role}",
            "{player} · приглашение: {role}",
        ),
        Key::ActiveGrant => ("{player} · {role}", "{player} · {role}"),
        Key::Demote => ("{player} → Member", "{player} → Участник"),
        Key::AcceptInvite => ("Accept invitation", "Принять приглашение"),
        Key::Decline => ("Decline", "Отказаться"),
        Key::Leave => ("Leave village", "Покинуть деревню"),
        Key::InviteReceived => (
            "Invitation to {name} · {role}. /settlement accept {name} or /settlement decline {name}",
            "Приглашение в {name} · {role}. /settlement accept {name} или /settlement decline {name}",
        ),
        Key::InviteSent => (
            "Invitation sent for {name} · {role}. Rights start on acceptance.",
            "Приглашение в {name} · {role} отправлено. Права появятся после принятия.",
        ),
        Key::Accepted => (
            "You joined {name} · {role}.",
            "Вы вступили в {name} · {role}.",
        ),
        Key::Declined => (
            "Invitation to {name} declined.",
            "Приглашение в {name} отклонено.",
        ),
        Key::Left => ("You left {name}.", "Вы покинули {name}."),
        Key::Revoked => ("Access to {name} withdrawn.", "Доступ к {name} отозван."),
        Key::AccessWithdrawn => (
            "Your invitation or role in {name} was revoked.",
            "Ваше приглашение или роль в {name} отозвали.",
        ),
        Key::Demoted => (
            "Management rights removed. Membership in {name} retained.",
            "Права управления сняты. Участие в {name} сохранено.",
        ),
        Key::NowMember => (
            "You are now a member of {name}. You can still contribute to storage.",
            "Теперь вы участник {name}. Вы по-прежнему можете пополнять склад.",
        ),
        Key::GrantDenied => (
            "Only the founder and co-owners manage roles. Only the founder can change co-owners or demote.",
            "Роли меняют основатель и совладельцы. Только основатель может менять совладельцев или понижать роли.",
        ),
        Key::PlayerNotHere => (
            "Enter the exact name or UUID of a player online in this dimension.",
            "Укажите точный ник или UUID игрока в этом измерении.",
        ),
        Key::AmbiguousPlayer => (
            "The name is ambiguous. Use a UUID or select the player in Village roles.",
            "Неоднозначное имя. Укажите UUID или выберите игрока в разделе «Роли в деревне».",
        ),
        Key::AlreadyInvited => (
            "This player already has a role or invitation in this settlement.",
            "У игрока уже есть роль или приглашение в этой деревне.",
        ),
        Key::GrantGone => (
            "No matching invitation or grant. Reopen the settlement menu.",
            "Такого приглашения или права нет. Откройте меню поселения заново.",
        ),
        Key::ManagersFull => (
            "Revoke an invitation or grant before inviting another player.",
            "Сначала отзовите одно из приглашений или выданных прав.",
        ),
        Key::PositionUnknown => ("Your position is unknown.", "Ваша позиция неизвестна."),
        Key::NoSettlement => (
            "No settlement here. Stand inside one, or found one with /settlement create <name> [radius].",
            "Здесь нет поселения. Встаньте внутрь или основайте своё: /settlement create <name> [radius].",
        ),
        Key::AdmissionUnavailable => (
            "Settlement command admission is unavailable.",
            "Приём команд поселения недоступен.",
        ),
        Key::Pages => (
            "Pages: main, mine, buildings, map, storage, certify, residents, production, army, projects, settings.",
            "Страницы: main, mine, buildings, map, storage, certify, residents, production, army, projects, settings.",
        ),
        Key::SettlementGone => (
            "That settlement no longer exists.",
            "Это поселение больше не существует.",
        ),

        Key::KindHouse => ("House", "Дом"),
        Key::KindStorage => ("Storage", "Склад"),
        Key::KindMine => ("Mine", "Шахта"),
        Key::KindLumberCamp => ("Lumber camp", "Лесопилка"),
        Key::KindBarracks => ("Barracks", "Казарма"),
        Key::KindWall => ("Wall section", "Секция стены"),
        Key::KindTower => ("Tower", "Башня"),
        Key::KindGate => ("Gate", "Ворота"),
        Key::KindWorkshop => ("{profession} workshop", "Мастерская: {profession}"),
        Key::CategoryHousing => ("Housing", "Жильё"),
        Key::CategoryStorage => ("Storage", "Склад"),
        Key::CategoryProduction => ("Production", "Производство"),
        Key::CategoryMilitary => ("Military", "Военное"),
        Key::CategoryFortification => ("Fortification", "Укрепления"),

        Key::TitleSettlement => ("Settlement {name}", "Поселение {name}"),
        Key::Autonomous => ("Autonomous (unclaimed)", "Автономное (без владельца)"),
        Key::Buildings => ("Buildings", "Постройки"),
        Key::ResidentsJobs => ("Residents & jobs", "Жители и работа"),
        Key::Projects => ("Construction", "Строительство"),
        Key::ProductionOrders => ("Production orders", "Заказы производства"),
        Key::Army => ("Army", "Армия"),

        Key::MaxLevel => (" - max level", " — максимальный уровень"),
        Key::ReadyFor => (" - ready for L{next}", " — готово к L{next}"),
        Key::More => ("(+{n} more)", "(ещё {n})"),
        Key::CertifyNew => ("Certify new building", "Сертифицировать постройку"),

        Key::TitleCertify => ("Certify building", "Сертификация постройки"),
        Key::Certify => ("Certify", "Сертифицировать"),
        Key::CheckHere => ("Check here", "Проверить здесь"),
        Key::InspectHelp => (
            "Stand inside the room, choose its type and Check here. Doors separate rooms.",
            "Встаньте внутри комнаты, выберите тип и нажмите «Проверить здесь». Двери разделяют комнаты.",
        ),
        Key::InspectOpenAir => (
            "No surrounding walls found. Stand inside a building (search limit: 64 blocks).",
            "Стены вокруг не найдены. Встаньте внутри постройки (предел поиска — 64 блока).",
        ),
        Key::InspectNotEnclosed => (
            "No enclosed room found. Close wall openings and stand inside one room.",
            "Замкнутая комната не найдена. Закройте проёмы в стенах и встаньте внутри одной комнаты.",
        ),
        Key::InspectTooLarge => (
            "The room is open or too large: at most 64 blocks per axis and 32768 blocks total. Enclose a smaller room.",
            "Комната не замкнута или слишком большая: до 64 блоков по оси и 32768 блоков всего. Отделите меньшую комнату.",
        ),
        Key::InspectUnloaded => (
            "The building extends into unloaded terrain. Load the surrounding chunks before checking.",
            "Часть постройки не загружена. Загрузите соседние чанки перед проверкой.",
        ),
        Key::InspectNoFloor => (
            "No solid floor found within eight blocks below you. Stand on the room's floor.",
            "Сплошной пол не найден в восьми блоках под вами. Встаньте на пол комнаты.",
        ),
        Key::InspectNoWorkPoint => (
            "No free matching chest or workstation within four blocks. Approach the work area and check again.",
            "В четырёх блоках нет свободного сундука или рабочего блока выбранного типа. Подойдите к рабочей площадке и проверьте снова.",
        ),
        Key::InspectNoWall => (
            "No free wall block within two blocks. Stand beside the wall and check again.",
            "В двух блоках нет свободного блока стены. Встаньте рядом со стеной и проверьте снова.",
        ),
        Key::InspectNoGate => (
            "No free gate door within four blocks. Approach the door in its frame and check again.",
            "В четырёх блоках нет свободной двери ворот. Подойдите к двери в раме и проверьте снова.",
        ),
        Key::InspectOccupied => (
            "This area overlaps another certificate. Stand in a separate work area or inside the existing building of the selected type.",
            "Площадка пересекается с другим сертификатом. Встаньте на отдельной площадке или внутри существующей постройки выбранного типа.",
        ),
        Key::LabelKind => ("Building type", "Тип постройки"),
        Key::ChooseKind => ("Choose a building type.", "Выберите тип постройки."),
        Key::Certified => (
            "Certified {kind} #{id} (level {level}).",
            "Постройка сертифицирована: {kind} #{id} (уровень {level}).",
        ),
        Key::CannotCertify => (
            "Cannot certify {kind}. Missing: {missing}.",
            "Не удалось сертифицировать {kind}. Не хватает: {missing}.",
        ),
        Key::BuildingGone => (
            "That building no longer exists.",
            "Эта постройка больше не существует.",
        ),
        Key::Upgraded => (
            "Building #{id} upgraded to level {level}.",
            "Постройка #{id} улучшена до уровня {level}.",
        ),
        Key::CannotUpgrade => (
            "Cannot upgrade #{id}. Missing: {missing}.",
            "Не удалось улучшить #{id}. Не хватает: {missing}.",
        ),

        Key::JobCancelled => ("cancelled", "отменён"),
        Key::JobDone => ("done", "готово"),
        Key::JobPaused => ("paused", "пауза"),
        Key::JobWaiting => ("waiting: {reason}", "ждёт: {reason}"),
        Key::JobWorking => ("working", "в работе"),
        Key::OrderRow => (
            "{id}: {recipe} {done}/{count} by {worker} - {status}",
            "{id}: {recipe} {done}/{count}, {worker} — {status}",
        ),
        Key::Resume => ("Resume {id}", "Продолжить {id}"),
        Key::Pause => ("Pause {id}", "Пауза {id}"),
        Key::Cancel => ("Cancel {id}", "Отменить {id}"),
        Key::NewOrder => ("New order", "Новый заказ"),
        Key::NoStation => (
            "No crafting table inside a certified workshop. Place a crafting table in a workshop and try again.",
            "В сертифицированной мастерской нет верстака. Поставьте верстак и повторите.",
        ),
        Key::StationRow => (
            "#{id} {kind}: {block} at {at}",
            "#{id} {kind}: {block} в {at}",
        ),
        Key::ChooseStation => ("Choose a workstation", "Выбор рабочего места"),
        Key::WhereWork => (
            "Where should the resident work?",
            "Где должен работать житель?",
        ),
        Key::StationGone => ("That workstation is gone.", "Это рабочее место исчезло."),
        Key::NoFreeResident => (
            "No free resident: bind villagers with /settlement bind, or wait for current orders to finish.",
            "Нет свободных жителей: привяжите жителей через /settlement bind или дождитесь окончания текущих заказов.",
        ),
        Key::TitleNewOrder => ("New production order", "Новый заказ производства"),
        Key::PickProduct => (
            "Select a resident and craft count. Workstation at {at}.",
            "Выберите жителя и число операций. Рабочее место в {at}.",
        ),
        Key::RecipeFacts => (
            "{recipe}\nPer craft — inputs: {inputs}\nOutputs: {outputs}\nDuration: {ticks} ticks",
            "{recipe}\nНа операцию — сырьё: {inputs}\nВыход: {outputs}\nДлительность: {ticks} тактов",
        ),
        Key::ExactComponents => (
            " [exact native components]",
            " [точные нативные компоненты]",
        ),
        Key::Quantity => ("Craft count", "Число операций"),
        Key::Resident => ("Resident", "Житель"),
        Key::FailureBusy => (
            "That resident already has an active order.",
            "У этого жителя уже есть активный заказ.",
        ),
        Key::FailureNotFound => (
            "Resident, workshop or recipe not found.",
            "Житель, мастерская или рецепт не найдены.",
        ),
        Key::FailureForbidden => (
            "That resident does not belong to this settlement.",
            "Этот житель не принадлежит этому поселению.",
        ),
        Key::FailureBlocked => (
            "The workstation is missing or blocked.",
            "Рабочее место отсутствует или заблокировано.",
        ),
        Key::FailureUnloaded => ("The workshop is not loaded.", "Мастерская не загружена."),
        Key::FailureOther => ("Refused: {reason}.", "Отказано: {reason}."),
        Key::OrderIncomplete => (
            "The order form was incomplete.",
            "Форма заказа заполнена не полностью.",
        ),
        Key::WorkshopGone => (
            "That workshop no longer exists.",
            "Эта мастерская больше не существует.",
        ),
        Key::WrongStation => (
            "That recipe needs a different workstation than the one chosen.",
            "Этому рецепту нужно другое рабочее место, не выбранное.",
        ),
        Key::NoStand => (
            "The resident cannot reach a free spot beside that workstation.",
            "Житель не может добраться до свободного места рядом со станком.",
        ),
        Key::OrderStarted => (
            "Order {job} started: {item} x{count}.",
            "Заказ {job} начат: {item} ×{count}.",
        ),
        Key::OrderGone => (
            "That order no longer exists.",
            "Этот заказ больше не существует.",
        ),
        Key::OrderUpdated => ("Order {job} updated.", "Заказ {job} обновлён."),
        Key::AutoCraft => ("Craft missing ingredients", "Крафтить недостающее"),
        Key::OrderPlanned => (
            "Order {job} planned: {steps}.",
            "Заказ {job} запланирован: {steps}.",
        ),
        Key::JobAwaitingStep => ("waiting for {job}", "ждёт {job}"),
        Key::AutoUnknownRecipe => ("unknown recipe {recipe}", "неизвестный рецепт {recipe}"),
        Key::AutoMissing => (
            "missing {count} {item}: not in storage and no recipe makes it",
            "не хватает {count} {item}: нет на складе и нет рецепта",
        ),
        Key::AutoCycle => (
            "missing {count} {item}: its recipes form a cycle ({recipes})",
            "не хватает {count} {item}: рецепты образуют цикл ({recipes})",
        ),
        Key::AutoTool => (
            "{recipe} needs the resident to carry {tool}",
            "для {recipe} житель должен нести {tool}",
        ),
        Key::AutoStation => (
            "{recipe} needs {station} inside a certified workshop",
            "для {recipe} нужен {station} в сертифицированной мастерской",
        ),
        Key::AutoTooLarge => (
            "the order needs more than {steps} steps or {portions} crafts per step",
            "заказу нужно больше {steps} шагов или {portions} крафтов на шаг",
        ),
        Key::AutoExists => ("order {job} already exists", "заказ {job} уже существует"),

        Key::NoSoldiers => (
            "No soldiers. Recruit an idle adult; equipment comes from settlement storage.",
            "Солдат нет. Наймите свободного взрослого: снаряжение берётся со склада поселения.",
        ),
        Key::Recruit => ("Recruit soldier", "Нанять солдата"),
        Key::FollowMe => ("Follow me", "Следовать за мной"),
        Key::GuardHere => ("Guard here", "Охранять здесь"),
        Key::Patrol => ("Patrol", "Патруль"),
        Key::Return => ("Return", "Вернуться"),
        Key::Dismiss => ("Dismiss", "Уволить"),
        Key::FollowMeAll => ("Follow me (all)", "Следовать за мной (все)"),
        Key::GuardHereAll => ("Guard here (all)", "Охранять здесь (все)"),
        Key::PatrolAll => ("Patrol (all)", "Патруль (все)"),
        Key::ReturnAll => ("Return (all)", "Вернуться (все)"),
        Key::TitleArmy => ("Army - {name}", "Армия — {name}"),
        Key::TitleSoldier => ("Soldier {id} - {name}", "Солдат {id} — {name}"),
        Key::SoldierButton => ("Soldier {id}", "Солдат {id}"),
        Key::Recruited => ("Recruited {uuid}.", "Нанят {uuid}."),
        Key::Dismissed => ("Dismissed {uuid}.", "Уволен {uuid}."),
        Key::SoldierGone => (
            "That soldier no longer exists.",
            "Этот солдат больше не существует.",
        ),
        Key::ChooseOrder => ("Choose an order.", "Выберите приказ."),
        Key::Ordered => (
            "Ordered {count} soldier(s).",
            "Приказ отдан: солдат {count}.",
        ),

        Key::OrderBlueprint => ("Order: {blueprint}", "Заказ: {blueprint}"),
        Key::ChooseBlueprint => (
            "Choose a blueprint to order.",
            "Выберите чертёж для заказа.",
        ),
        Key::PendingOrder => (
            "Pending #{index}: {blueprint} L{level} · {reason}",
            "В очереди #{index}: {blueprint} ур. {level} · {reason}",
        ),
        Key::PendingBusy => ("busy", "идёт другая стройка"),
        Key::PendingMaterials => ("waiting for materials", "не хватает материалов"),
        Key::PendingSite => ("waiting for a site", "ожидание места для стройки"),
        Key::PendingExpansion => (
            "no room; review expansion in Settings",
            "места нет; расширение доступно в настройках",
        ),
        Key::CancelPending => ("Cancel pending order", "Отменить заказ в очереди"),
        Key::PendingCancelled => ("Pending order cancelled.", "Заказ в очереди отменён."),
        Key::Status => ("Status", "Статус"),

        Key::SettingsBody => (
            "Name: {name}\nRadius: {radius} blocks (grows with population)\nRevision: {revision}\nExpansion requires a funded building with no suitable site inside the village.",
            "Название: {name}\nРадиус: {radius} блоков (растёт с населением)\nРевизия: {revision}\nРасширение доступно, если материалы есть, а места для постройки в деревне нет.",
        ),
        Key::RadiusUnloaded => (
            "Part of the village is not loaded. Load the whole area to check sites.",
            "Часть деревни не загружена. Для проверки участков загрузите всю территорию.",
        ),
        Key::RadiusUncertain => (
            "Site check inconclusive. The builders will check again.",
            "Не все участки удалось проверить. Строители повторят проверку.",
        ),
        Key::RadiusLimit => (
            "The village is already at its maximum radius.",
            "Достигнут предельный радиус деревни.",
        ),
        Key::RadiusClaimed => (
            "An outpost claim blocks expansion to {target}.",
            "Расширению до {target} мешает территория заставы.",
        ),
        Key::RadiusNoLot => (
            "No suitable site found on loaded ground within radius {target}.",
            "На загруженной территории в радиусе {target} подходящего места не найдено.",
        ),
        Key::RadiusScouting => (
            "No room inside. Checking sites out to radius {target}.",
            "Внутри места нет. Ищем участок в радиусе {target}.",
        ),
        Key::RadiusOffer => (
            "No room inside. A site was found within radius {target}.",
            "Внутри места нет. Найден участок в радиусе {target}.",
        ),
        Key::RadiusChecking => (
            "Rechecking sites. Expansion to {target} will proceed only if still needed.",
            "Повторно проверяем участки. Радиус вырастет до {target}, только если места всё ещё нет.",
        ),
        Key::RadiusExpand => ("Expand to {target}", "Расширить до {target}"),
        Key::Rename => ("Rename", "Переименовать"),
        Key::TitleSettings => ("Settings - {name}", "Настройки — {name}"),
        Key::NewName => (
            "New name (letters, digits, - _)",
            "Новое имя (буквы, цифры, - _)",
        ),
        Key::EnterName => ("Enter a name.", "Введите имя."),
        Key::Renamed => ("Renamed to {name}.", "Переименовано в {name}."),

        Key::Map => ("Map", "Карта"),
        Key::MapTerritory => ("Territory, radius {radius}", "Территория, радиус {radius}"),
        Key::MapOutside => ("Outside the settlement", "За пределами поселения"),
        Key::MapYou => ("You", "Вы"),
        Key::MapYouAt => ("You are here: {x} {z}", "Вы здесь: {x} {z}"),
        Key::MapSiteAt => (
            "Construction: {blueprint} L{level}\n{from} .. {to}",
            "Стройка: {blueprint} L{level}\n{from} .. {to}",
        ),
        Key::MapBuilding => (
            "{kind} #{seq} L{level}\n{from} .. {to}",
            "{kind} #{seq} L{level}\n{from} .. {to}",
        ),
        Key::MapWorkshops => ("Workshops", "Мастерские"),
        Key::MapUnpavedRoad => (
            "Street plan: unpaved road\n{from} .. {to}",
            "План улиц: дорога без покрытия\n{from} .. {to}",
        ),
        Key::MapUnpavedRoads => ("Road (planned)", "Дорога (план)"),
        Key::MapPavedRoad => (
            "Paved road\n{from} .. {to}",
            "Дорога (замощена)\n{from} .. {to}",
        ),
        Key::MapPavedRoads => ("Road (paved)", "Дорога (замощена)"),
        Key::MapLampSite => (
            "Street plan: lamp post site\n{at}",
            "План улиц: место фонаря\n{at}",
        ),
        Key::MapLampSites => ("Lamp (planned)", "Фонарь (план)"),
        Key::MapScale => (
            "1 cell = {scale}×{scale} blocks, north up",
            "1 клетка = {scale}×{scale} {blocks}, север сверху",
        ),
        Key::MapEmpty => ("No buildings yet.", "Построек пока нет."),
    }
}

/// Text for `key` in `lang`.
#[must_use]
pub(crate) fn text(lang: Lang, key: Key) -> &'static str {
    let (english, russian) = pair(key);
    match lang {
        Lang::En => english,
        Lang::Ru => russian,
    }
}

/// Russian noun form for a count: `one` for 1, 21, 101; `few` for 2-4, 22-24;
/// `many` for 0, 5-20, 25-30, 111-114 and every other number.
#[must_use]
pub(crate) fn plural(
    n: u64,
    one: &'static str,
    few: &'static str,
    many: &'static str,
) -> &'static str {
    let last_two = n % 100;
    let last = n % 10;
    if (11..=14).contains(&last_two) {
        many
    } else if last == 1 {
        one
    } else if (2..=4).contains(&last) {
        few
    } else {
        many
    }
}

/// Count of item kinds the receipt left out: "and N more item kinds" /
/// «и ещё N вид|вида|видов».
#[must_use]
pub(crate) fn more_material_kinds(lang: Lang, n: usize) -> String {
    fill(
        text(lang, Key::MoreMaterialKinds),
        &[
            ("n", &n.to_string()),
            ("kind", plural(n as u64, "вид", "вида", "видов")),
        ],
    )
}

/// Map cell size: "1 cell = S×S blocks" / «1 клетка = S×S блок|блока|блоков».
#[must_use]
pub(crate) fn map_scale(lang: Lang, scale: i32) -> String {
    let scale = scale.max(0);
    fill(
        text(lang, Key::MapScale),
        &[
            ("scale", &scale.to_string()),
            (
                "blocks",
                plural(
                    u64::try_from(scale).unwrap_or_default(),
                    "блок",
                    "блока",
                    "блоков",
                ),
            ),
        ],
    )
}

/// The single display-name table for construction, project cards and map labels.
pub(crate) fn blueprint(lang: Lang, id: &str) -> &'static str {
    let (en, ru) = match id {
        "house" => ("House", "Дом"),
        "storage" => ("Storage", "Склад"),
        "farm" => ("Farm", "Ферма"),
        "mason" => ("Mason's workshop", "Мастерская каменщика"),
        "shepherd" => ("Shepherd's workshop", "Мастерская пастуха"),
        "lumber_camp" => ("Lumber camp", "Лесопилка"),
        "mine" => ("Mine", "Шахта"),
        "barracks" => ("Barracks", "Казарма"),
        "wall" => ("Wall", "Стена"),
        "watch_tower" => ("Watchtower", "Сторожевая башня"),
        "gate" => ("Gate", "Ворота"),
        "armorer" => ("Armorer's workshop", "Мастерская бронника"),
        "butcher" => ("Butcher's workshop", "Мастерская мясника"),
        "cartographer" => ("Cartographer's workshop", "Мастерская картографа"),
        "cleric" => ("Cleric's workshop", "Мастерская священника"),
        "fisherman" => ("Fisherman's workshop", "Мастерская рыбака"),
        "fletcher" => ("Fletcher's workshop", "Мастерская лучника"),
        "leatherworker" => ("Leatherworker's workshop", "Мастерская кожевника"),
        "librarian" => ("Librarian's workshop", "Мастерская библиотекаря"),
        "toolsmith" => ("Toolsmith's workshop", "Мастерская инструментальщика"),
        "weaponsmith" => ("Weaponsmith's workshop", "Мастерская оружейника"),
        "spanish_house" => ("Spanish house", "Испанский дом"),
        "spanish_church" => ("Spanish church", "Испанская церковь"),
        "spanish_plaza" => ("Spanish plaza", "Испанская площадь"),
        "spanish_fortress" => ("Spanish fortress", "Испанская крепость"),
        "spanish_wall" => ("Spanish wall", "Испанская стена"),
        "perimeter" => ("Wall section", "Секция стены"),
        "perimeter_gate" => ("Gate", "Ворота"),
        "well" => ("Well", "Колодец"),
        "furnace" => ("Furnace", "Печь"),
        "road" => ("Road", "Дорога"),
        "lamp" => ("Street lamp", "Фонарь"),
        "meadow" => ("Meadow clearing", "Расчистка луга"),
        _ => ("Unknown blueprint", "Неизвестный чертёж"),
    };
    match lang {
        Lang::En => en,
        Lang::Ru => ru,
    }
}

/// Names shared by workshop certificates and resident cards.
pub(crate) fn profession(lang: Lang, profession: mc_villager::VillagerProfession) -> &'static str {
    use mc_villager::VillagerProfession as P;
    let (en, ru) = match profession {
        P::None => ("Unemployed", "Безработный"),
        P::Nitwit => ("Nitwit", "Бездельник"),
        P::Armorer => ("Armorer", "Бронник"),
        P::Butcher => ("Butcher", "Мясник"),
        P::Cartographer => ("Cartographer", "Картограф"),
        P::Cleric => ("Cleric", "Священник"),
        P::Farmer => ("Farmer", "Фермер"),
        P::Fisherman => ("Fisherman", "Рыбак"),
        P::Fletcher => ("Fletcher", "Лучник"),
        P::Leatherworker => ("Leatherworker", "Кожевник"),
        P::Librarian => ("Librarian", "Библиотекарь"),
        P::Mason => ("Mason", "Каменщик"),
        P::Shepherd => ("Shepherd", "Пастух"),
        P::Toolsmith => ("Toolsmith", "Инструментальщик"),
        P::Weaponsmith => ("Weaponsmith", "Оружейник"),
        P::Miner => ("Miner", "Шахтёр"),
        P::Lumberjack => ("Lumberjack", "Лесоруб"),
        P::Builder => ("Builder", "Строитель"),
        P::Soldier => ("Soldier", "Солдат"),
    };
    match lang {
        Lang::En => en,
        Lang::Ru => ru,
    }
}

pub(super) fn discovery_refusal(
    lang: Lang,
    reason: super::building_discovery::Refusal,
) -> &'static str {
    use super::building_discovery::Refusal;
    text(
        lang,
        match reason {
            Refusal::OpenAir => Key::InspectOpenAir,
            Refusal::NotEnclosed => Key::InspectNotEnclosed,
            Refusal::TooLarge => Key::InspectTooLarge,
            Refusal::Unloaded => Key::InspectUnloaded,
            Refusal::NoFloor => Key::InspectNoFloor,
            Refusal::NoWorkPoint => Key::InspectNoWorkPoint,
            Refusal::NoWall => Key::InspectNoWall,
            Refusal::NoGate => Key::InspectNoGate,
            Refusal::Occupied => Key::InspectOccupied,
        },
    )
}

/// Certificate geometry counters and the action that satisfies each counter.
pub(crate) fn requirement(lang: Lang, code: &str) -> (&str, &'static str) {
    let (en, ru, en_action, ru_action) = match code {
        "footprint" => (
            "floor area",
            "площадь пола",
            "complete the solid floor",
            "достройте сплошной пол",
        ),
        "height" => (
            "height",
            "высота",
            "increase the building height",
            "увеличьте высоту постройки",
        ),
        "beds" => (
            "beds",
            "кровати",
            "add the missing complete beds",
            "добавьте недостающие кровати целиком",
        ),
        "roof" => (
            "roof",
            "крыша",
            "close the holes in the roof",
            "закройте отверстия в крыше",
        ),
        "enclosure" => (
            "perimeter walls",
            "стены по периметру",
            "close gaps in the walls",
            "закройте дыры в стенах",
        ),
        "entrance" => (
            "doors",
            "дверь",
            "add the missing doors",
            "добавьте недостающие двери",
        ),
        "workstations" => (
            "workstations",
            "рабочие блоки",
            "add the missing workstations",
            "добавьте недостающие рабочие блоки",
        ),
        "containers" => (
            "chests/barrels",
            "сундуки/бочки",
            "add the missing chests or barrels",
            "добавьте недостающие сундуки или бочки",
        ),
        "wall length" => (
            "wall length",
            "длина стены",
            "extend the wall",
            "удлините стену",
        ),
        "wall height" => (
            "wall height",
            "высота стены",
            "raise the wall",
            "нарастите стену",
        ),
        "continuous wall" => (
            "continuous wall",
            "непрерывная стена",
            "close gaps in the wall",
            "закройте разрывы стены",
        ),
        "gate frame" => (
            "gate frame",
            "рама ворот",
            "complete the gate frame",
            "достройте раму ворот",
        ),
        _ => return (code, text(lang, Key::InspectHelp)),
    };
    match lang {
        Lang::En => (en, en_action),
        Lang::Ru => (ru, ru_action),
    }
}

/// Substitute `{name}` placeholders; unknown placeholders stay verbatim.
#[must_use]
pub(crate) fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open + 1..];
        let Some(close) = tail.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let key = &tail[..close];
        match args.iter().find(|(name, _)| *name == key) {
            Some((_, value)) => out.push_str(value),
            None => {
                out.push('{');
                out.push_str(key);
                out.push('}');
            }
        }
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_prefix_selects_russian_and_everything_else_is_english() {
        assert_eq!(Lang::of(Some("ru_ru")), Lang::Ru);
        assert_eq!(Lang::of(Some("ru")), Lang::Ru);
        assert_eq!(Lang::of(Some("ru_RU")), Lang::Ru);
        assert_eq!(Lang::of(Some("en_us")), Lang::En);
        assert_eq!(Lang::of(Some("de_de")), Lang::En);
        assert_eq!(Lang::of(Some("")), Lang::En);
        assert_eq!(Lang::of(None), Lang::En);
    }

    #[test]
    fn every_project_kind_has_a_display_name() {
        // Every kind the planner can put on the Construction dialog: the layout
        // infrastructure ids and the one-cell autonomous furnace workstation. An
        // unnamed kind prints "Unknown blueprint" to the player and stops the
        // civilization gate's dialog read (seed 24, 2026-11-24: `furnace`).
        use crate::settlements::layout::{GATE, LAMP, MEADOW, PERIMETER, ROAD, WELL};
        for id in [
            ROAD,
            LAMP,
            MEADOW,
            PERIMETER,
            GATE,
            WELL,
            crate::settlements::construction::furnace::NAME,
        ] {
            assert_ne!(blueprint(Lang::En, id), "Unknown blueprint", "{id}");
            assert_ne!(blueprint(Lang::Ru, id), "Неизвестный чертёж", "{id}");
        }
        assert_eq!(
            blueprint(Lang::En, crate::settlements::construction::furnace::NAME),
            "Furnace"
        );
        assert_eq!(
            blueprint(Lang::Ru, crate::settlements::construction::furnace::NAME),
            "Печь"
        );
    }

    #[test]
    fn every_layout_infrastructure_project_has_a_display_name() {
        use crate::settlements::layout::{GATE, LAMP, MEADOW, PERIMETER, ROAD, WELL};
        for id in [ROAD, LAMP, MEADOW, PERIMETER, GATE, WELL] {
            assert_ne!(blueprint(Lang::En, id), "Unknown blueprint", "{id}");
            assert_ne!(blueprint(Lang::Ru, id), "Неизвестный чертёж", "{id}");
        }
        assert_eq!(blueprint(Lang::En, PERIMETER), "Wall section");
        assert_eq!(blueprint(Lang::Ru, PERIMETER), "Секция стены");
        assert_eq!(blueprint(Lang::En, GATE), "Gate");
        assert_eq!(blueprint(Lang::Ru, GATE), "Ворота");
        assert_eq!(blueprint(Lang::En, WELL), "Well");
        assert_eq!(blueprint(Lang::Ru, WELL), "Колодец");
    }

    #[test]
    fn fill_replaces_known_placeholders_only() {
        assert_eq!(
            fill("Owner: {owner} ({n})", &[("owner", "Mayor")]),
            "Owner: Mayor ({n})"
        );
        assert_eq!(fill("no holes", &[]), "no holes");
        assert_eq!(fill("{a}{a}", &[("a", "x")]), "xx");
    }

    #[test]
    fn russian_plural_picks_one_few_many() {
        for (n, expected) in [
            (0, "видов"),
            (1, "вид"),
            (2, "вида"),
            (4, "вида"),
            (5, "видов"),
            (11, "видов"),
            (12, "видов"),
            (14, "видов"),
            (21, "вид"),
            (22, "вида"),
            (25, "видов"),
            (101, "вид"),
            (111, "видов"),
            (112, "видов"),
        ] {
            assert_eq!(plural(n, "вид", "вида", "видов"), expected, "n = {n}");
        }
    }

    #[test]
    fn counters_agree_with_their_counts_in_both_languages() {
        assert_eq!(more_material_kinds(Lang::Ru, 1), "и ещё 1 вид");
        assert_eq!(more_material_kinds(Lang::Ru, 2), "и ещё 2 вида");
        assert_eq!(more_material_kinds(Lang::Ru, 5), "и ещё 5 видов");
        assert_eq!(more_material_kinds(Lang::Ru, 21), "и ещё 21 вид");
        assert_eq!(more_material_kinds(Lang::En, 2), "and 2 more item kinds");
        assert_eq!(map_scale(Lang::Ru, 1), "1 клетка = 1×1 блок, север сверху");
        assert_eq!(map_scale(Lang::Ru, 2), "1 клетка = 2×2 блока, север сверху");
        assert_eq!(
            map_scale(Lang::Ru, 8),
            "1 клетка = 8×8 блоков, север сверху"
        );
        assert_eq!(map_scale(Lang::En, 8), "1 cell = 8×8 blocks, north up");
    }
}
