store-maintenance-title = Оптимизация хранилища
store-clean-title = Очистка
store-clean-description = Удаление неиспользуемых данных из /nix/store.
store-clean-hint = Чтобы освободить место от старых поколений NixOS, сначала удалите их в «Истории сборок», затем запустите очистку.
store-maintenance-cancel = Отменить
store-clean-start = Очистить
store-clean-running = Идёт очистка…
store-clean-interrupting = Прерывание очистки…
store-clean-interrupt-failed = Не удалось прервать очистку. Попробуйте ещё раз.
store-clean-freed = Освобождено { $amount }.
store-clean-empty = Очищать нечего.
store-clean-completed = Очистка завершена.
store-clean-interrupted = Очистка прервана.
store-clean-failed = Не удалось очистить хранилище. Подробности в журнале.
store-optimise-title = Оптимизация
store-optimise-description = Экономия места в /nix/store за счёт жёстких ссылок.
store-optimise-hint = Одинаковые файлы занимают место на диске один раз и остаются доступны по своим путям.
store-optimise-start = Оптимизировать
store-optimise-running = Идёт оптимизация…
store-optimise-interrupting = Прерывание оптимизации…
store-optimise-interrupt-failed = Не удалось прервать оптимизацию. Попробуйте ещё раз.
store-optimise-freed = Сэкономлено { $amount }.
store-optimise-completed = Оптимизация завершена.
store-optimise-interrupted = Оптимизация прервана.
store-optimise-failed = Не удалось оптимизировать хранилище. Подробности в журнале.
store-estimate-start = Оценить
store-estimate-tooltip = Оценить, сколько будет освобождено
store-estimate-running = Оценка объёма…
store-estimate-interrupting = Прерывание оценки…
store-estimate-interrupt-failed = Не удалось прервать оценку. Попробуйте ещё раз.
store-estimate-interrupted = Оценка прервана.
store-estimate-failed = Не удалось оценить объём. Подробности в журнале.
store-estimate-result = Будет удалено: примерно { $amount } { $unit ->
    [mib] МиБ
   *[gib] ГиБ
    }
store-estimate-help = Оценка основана на размерах путей в архивном формате Nix (NAR). На диске несколько путей могут ссылаться на одни и те же данные. К моменту очистки список путей тоже может измениться.
