overview-unconfigured = Укажите репозиторий в настройках
overview-repository = Используется репозиторий { $path }
overview-repository-working-copy =
    { $state ->
        [missing] Рабочая копия: —
        [dirty] Рабочая копия: { $branch }, коммит { $commit } (dirty)
       *[clean] Рабочая копия: { $branch }, коммит { $commit }
    }
overview-repository-pending = Будет переключено на: { $branch }, коммит { $commit }
overview-repository-branch = ветка { $name }
overview-repository-detached = HEAD вне ветки
overview-repository-no-commit = —
overview-add-to-boot = Добавить в загрузку
overview-add-to-boot-help = Обновляет меню загрузчика и выбирает эту конфигурацию для загрузки по умолчанию. Чтобы применить её сразу, также включите «Активировать».
overview-activate = Активировать
overview-build = Собрать
overview-apply = Применить
overview-download = Скачать изменения
overview-git-unavailable = Git недоступен. Чтобы загружать изменения, установите Git или добавьте его в PATH.
overview-download-running = Загрузка изменений…
overview-download-success = Локальная ветка синхронизирована.
overview-download-unchanged = Изменений нет. Локальная ветка уже актуальна.
overview-download-path = Не удалось открыть или создать репозиторий по указанному пути.
overview-download-not-repository = Указанный путь уже существует и должен вести к корню рабочей копии Git.
overview-download-origin = Адрес Git-репозитория не совпадает со ссылкой на GitHub в настройках.
overview-download-local-changes = Перед загрузкой сохраните локальные правки в другом месте или уберите их через git stash.
overview-download-inspect = Не удалось проверить рабочую копию.
overview-download-clone = Не удалось клонировать ветку из GitHub. Проверьте ссылку, ветку и токен доступа в настройках.
overview-download-fetch = Не удалось получить ветку из GitHub. Проверьте имя ветки и токен доступа в настройках.
overview-download-checkout = Не удалось переключиться на загруженную ревизию.
overview-download-revision = Не удалось подтвердить, что выбранная ветка совпадает с загруженной ревизией.
overview-rebuild-tool-unavailable = Для обновления системы нужен исполняемый файл { $program }.
overview-rebuild-requires-revision = Перед обновлением системы загрузите выбранную ветку.
overview-rebuild-step-inspect = Проверка репозитория
overview-rebuild-step-authorize = Запрос прав для применения конфигурации
overview-rebuild-step-build = Сборка конфигурации
overview-rebuild-download = { $status } ↓ { $done } { overview-rebuild-download-unit }
overview-rebuild-download-total = { $status } ↓ { $done } / { $total } { overview-rebuild-download-unit }
overview-rebuild-download-speed = { $progress } · { $speed } { overview-rebuild-download-unit }/с
overview-rebuild-download-unit = { $unit ->
    [bytes] Б
    [kib] КиБ
    [mib] МиБ
   *[gib] ГиБ
    }
overview-rebuild-step-register = Регистрация системного поколения
overview-rebuild-step-boot = Обновление загрузчика
overview-rebuild-step-activate = Активация конфигурации
overview-rebuild-step-switch = Обновление загрузчика и активация конфигурации
overview-rebuild-running = { $step }…
overview-journal-interrupt = Прервать
overview-rebuild-interrupting = Прерывание операции…
overview-rebuild-build-success = Конфигурация собрана.
overview-rebuild-activate-success = Конфигурация активирована.
overview-rebuild-boot-success = Новая система выбрана для следующей загрузки. Текущий сеанс продолжает работу.
overview-rebuild-switch-success = Конфигурация применена и выбрана для следующей загрузки.
overview-rebuild-cancelled = Запрос пароля отменён.
overview-rebuild-authorization = Не удалось авторизовать обновление. Проверьте polkit и графический агент аутентификации.
overview-rebuild-exited = Этап «{ $step }» завершился с ошибкой (код { $code }).
overview-rebuild-interrupted = Этап «{ $step }» прерван.
overview-rebuild-launch-failed = Не удалось запустить этап «{ $step }».
overview-rebuild-wait-failed = Не удалось определить результат этапа «{ $step }».
overview-rebuild-invalid-repository = Не удалось проверить рабочую копию. Сверьте репозиторий в настройках и загрузите изменения.
overview-rebuild-hostname = Не удалось определить имя компьютера.
overview-rebuild-invalid-path = Не удалось использовать путь к репозиторию как ссылку на flake.
overview-rebuild-missing-flake = В указанной поддиректории не найден flake.nix.
overview-rebuild-build-result = Результат сборки недоступен. Соберите конфигурацию заново.
overview-rebuild-build-outdated = Состояние репозитория изменилось. Соберите конфигурацию заново.
overview-journal-title = Логи
overview-show-journal = Развернуть журнал
overview-hide-journal = Свернуть журнал
overview-search-journal = Поиск по логам (Ctrl+F)
overview-search-placeholder = Найти в логах
overview-search-previous = Предыдущее совпадение
overview-search-next = Следующее совпадение
overview-search-close = Закрыть поиск
overview-search-count = { $current } / { $total }
overview-journal-history = Посмотреть старые логи
overview-journal-history-date = { DATETIME_LOCAL($timestamp, pattern: "%d.%m.%Y, %H:%M:%S") }
overview-journal-history-banner = Запуск { overview-journal-history-date }
overview-journal-history-errors = Ошибок: { $count }
overview-journal-history-loading = Загружается история логов…
overview-journal-history-loading-log = Загружаются логи…
overview-journal-history-empty = Сохранённых логов пока нет
overview-journal-history-list-error = Не удалось загрузить историю логов
overview-journal-history-read-error = Не удалось прочитать файл логов
overview-journal-history-close = Вернуться к текущим логам
overview-delete-archived-journal = Удалить логи этого запуска
overview-journal-delete-confirm = Удалить логи?
overview-journal-delete-actions = Действий: { $count }
overview-journal-delete-cancel = Отмена
overview-journal-delete-confirm-button = Удалить
overview-journal-history-delete-active = Файлы логов этого запуска сейчас используются
overview-journal-history-delete-error = Не удалось удалить логи этого запуска
overview-copy-journal = Скопировать логи
overview-clear-journal = Очистить логи
overview-journal-empty = Здесь появится вывод команд.

overview-cache-load-error = Не удалось прочитать сохранённые сведения о кеше. Откройте настройки кеша, чтобы забыть сведения или заново подключить кеш.
overview-cache-expired = Срок действия токена кеша { $cache } истёк ({ $date }).
overview-cache-expiring = Срок действия токена кеша { $cache } скоро истечёт ({ $date }).
overview-rebuild-step-history = Подготовка истории сборок
overview-rebuild-history-error = Не удалось прочитать или сохранить историю сборок.
overview-rebuild-busy = В другом окне уже идёт сборка или применение конфигурации. Повторите попытку после завершения.
overview-rebuild-lock-error = Не удалось заблокировать файл сборки в каталоге состояния приложения.
overview-rebuild-target-unavailable = Выбранная конфигурация недоступна или уже активна. Обновите историю сборок.
