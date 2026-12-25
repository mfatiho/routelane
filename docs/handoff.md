# RouteLane — geliştirici devir belgesi

Güncelleme: 25 Aralık 2026. Bu belge, devralan geliştiricinin geçmiş kararları bulması ve yarım kalan işi güvenli şekilde sürdürmesi içindir. Kalıcı devir kaydı `docs/handoff.md` dosyasıdır; `/tmp` kopyasına veya oturumlar arası asistan hafızasına bağımlı değildir. Ayrıntılı değişiklik geçmişinin kaynağı Git ve aşağıdaki depo belgeleridir.

## En son kayıt — belgelerin yenilenmesi (25 Aralık 2026)

Yalnız belgeler ve belge sözleşmesi testi değişti; ürün kodu 0.1.4 ile aynı.

- **Yeni düzen:** `README.md` ve `README.tr.md` kısa giriş; `docs/user-guide.md` ve `docs/kullanim-kilavuzu.md` kullanım; `docs/cli.md` komut satırı ve yapılandırma; `docs/architecture.md` sınırlar ve sürümler; `docs/development.md` derleme, test, yayın durumu; `docs/README.md` dizin.
- **Eskiyenler düzeltildi:** Genel Bakış/tepsi ve sistem ana bağlantısı belgeleri bugünkü ekrana göre yazıldı. Dört eski doğrulama kaydına tarih ve özet eklendi, içerikleri değişmedi. `CLAUDE.md` içindeki eski IPC sürümü ve DNS bilgisi düzeltildi.
- **Ekran görüntüleri:** `docs/screenshots/{en,tr}/`; GTK testinin 25 Aralık'taki örnek verisi. 11 Kasım'ın görüntüleri kaldırıldı (git geçmişinde).
- **Kural:** Ekran metni veya davranış değişince iki kılavuz birlikte güncellenir. `tests/primary_packaging_contract.rs` belgelerde bulunması gereken bilgileri denetler.
- **Sonraki adım:** Kullanıcının 0.1.4'ü gerçek VINN ile denemesi. Önerilen sıradaki özellik: kablo takılıyken internet kesintisini algılama; kullanıcı kararı ve tasarımı bekliyor.

## Önceki kayıt — kota dolmadan bağlantıyı durdurma (25 Aralık 2026)

Tasarım: `docs/superpowers/specs/2026-12-25-quota-stop-design.md` (1. yaklaşımı kullanıcı onayladı); plan: `docs/superpowers/plans/2026-12-25-quota-stop.md`.

- **Ne yapar:** Kota penceresindeki “Kota dolmadan bağlantıyı durdur” (`routing.quota_stop`, varsayılan kapalı) profil uygulanırken bir kez onaylanır. Kullanım durdurma noktasına (varsayılan %95) gelince helper, `inet routelane` içindeki `quota_stop` zinciriyle o arayüzden çıkan her şeyi düşürür; bağlantının kendi yerel ağı açık kalır, hiçbir şey başka bağlantıya geçmez. Yeni dönem, artırılan kota, düzeltilen kullanım veya “Bu dönem yine de kullan” ile açılır.
- **Yetki sınırı:** Yeni `Helper2.SetStoppedConnections` Polkit sormaz; onayı veren kullanıcıyı, onaylı profildeki listeyi, `Armed` durumunu ve beklenen nesli ister. Her değişiklik tek atomik yığındır. Durdurma günlükte `RuntimeRecord.stopped` içinde durur; yedeğe geçişte, helper yeniden başlayınca ve aynı kullanıcının yeniden uygulamasında korunur.
- **Ölçüm:** Durdurma noktasına 4 GB kala veya bir değişiklik başarısızsa 2 saniyede bir, yoksa 30 saniyede bir.
- **Sürümler:** Yapılandırma 4, IPC 5, helper protokolü 3, günlük 3 aynı; kullanılmayan alanlar yazılmaz.
- **Yerel doğrulama:** `cargo test --all-targets` 785 geçti, 0 başarısız, 5 atlandı; izole GTK (kota penceresi ve “Bu dönem yine de kullan” düğmesi dahil), biçim ve iki özellik kümesinde Clippy geçti. Üç helper koruması bir kopyada bilerek bozuldu, testler üçünü de yakaladı. Helper kodunun testleri koddan sonra yazıldı. Bağımlılıklar değişmedi; RustSec karşılaştırmasında bilinen açık yok, 5 bilgi notu sürüyor.
- **VM kanıtı:** Kullanıcının onayladığı tek kullanımlık `routelane-test-u2404-20261225q` (Ubuntu 24.04.5 x86_64, çekirdek 6.8.0-155, nft 1.0.9, systemd 255, polkit 124); iş bitince silindi. Kod `6283eaf`; dosyaların sha256 değerleri VM içinde doğrulandı.
  - **Çekirdek paketi:** standart ve strict RPF, ikisi de 30 geçti, 0 başarısız. Yeni senaryo açık IPv4 ve IPv6 oturumunun, yeni bağlantıların ve yönlendirilen (sanal makine) IPv4 paketinin durduğunu, diğer bağlantıya geçmediğini, yedeğe geçişin durdurmayı açmadığını ve kaldırınca açıldığını gösterir.
  - **Kullanıcı akışı (`tests/root/quota_stop_acceptance.sh`) PASS:** kurulu paket, gerçek daemon, D-Bus ve Polkit. İzin geri çekildikten sonra 100 Mbit/s indirme 190 MB noktasından 11–12 MB sonra durdu (3 deneme); kuralsız trafik de durdu; `kill -9` ve daemon yeniden başlatması durdurmayı açmadı; kota değişikliği ve “yine de kullan” yaklaşık 1–1,5 saniyede etkili oldu.
  - **Sistem veri yolu PASS:** yeni paketle ve önceki paketten (`197562c`) etkinken yükseltmeyle.
- **NOT VERIFIED:** Debian, Fedora, diğer Ubuntu sürümleri, aarch64, etkileşimli Polkit penceresi, gerçek GNOME'da arayüz/tepsi, gerçek VINN cihazı, yönlendirilen IPv6. Gerçek saatte dönem yenilenmesi yalnız sahte saatle sınandı. Bağımsız inceleme yapılmadı.
- **Bilinen sınırlar:** Yönlendirme veya daemon kapalıyken çalışmaz; ölçüm aralığı ve yoldaki paketler kadar aşabilir; başka bir değişikliğin parola penceresi açıkken durdurma onu bekler.
- **Paket:** `dist/routelane_0.1.4_amd64.8z0J0S.deb` (sha256 `b1424afa…`). VM'de denenen 0.1.3 paketi (`fbe2fce8…`; kopyası `.superpowers/sdd/2026-12-25-quota-stop/vm/new.deb`) ile arasındaki tek kaynak farkı sürüm numarasıdır; 0.1.4 dosyasının kendisi VM'de çalıştırılmadı. Yerel denetimler 0.1.4 ile yeniden geçti (785 geçti, 0 başarısız, 5 atlandı). Günlükler yerelde `.superpowers/sdd/2026-12-25-quota-stop/vm/`.
- **Sonraki adım:** Kullanıcının kurup gerçek VINN ile denemesi.

## Önceki kayıt — VM denemesi: DNS, otomatik adresler, güvenlik düzeltmeleri (25 Aralık 2026)

- **Ortam:** Kullanıcının onayladığı tek kullanımlık `routelane-test-u2404-20261225` (Ubuntu 24.04.5 x86_64, çekirdek 6.8.0-155, systemd 255, nft 1.0.9, polkit 124); iş bitince silindi. Kod `197562c`; dosyaların sha256 değerleri VM içinde doğrulandı. Diğer VM'lere ve host ağına dokunulmadı.
- **DNS (`tests/root/rule_dns_acceptance.sh`) PASS:** gerçek systemd-resolved ve kurulu helper servisi. `PreserveSystem` ve `UsePrimary` altında site adını yalnız kuralın bağlantısı gördü; diğer adlar ve şirket alan adı değişmedi; `kill -9` sonrası adlar korundu; temizlik alan adı listelerini geri getirdi.
- **NetworkManager 1.46 ölçümü:** bağlantı yeniden kurulunca, diğer bağlantı kapanıp açılınca ve kablo geri gelince adlar yaklaşık 0,2–0,3 saniye eksik kaldı (her durum bir kez ölçüldü). Çekirdek olayı üretmeyen silmede geri ekleme 60 saniye sürdü.
- **Kullanıcı akışı PASS:** normal kullanıcı, daemon ve `routelanectl`: onaysız uygulama reddedildi; daemon'un sorgusu, programın sorgusu ve `explain` yalnız kuralın bağlantısına gitti; kapatınca adlar silindi.
- **Sistem veri yolu ve yükseltme PASS:** yabancı kullanıcının etkinleştirme, adres ekleme ve temizleme çağrıları reddedildi, `Inspect` kuralları göstermedi; etkinken paket yükseltmesi durumu korudu.
- **Çekirdek paketi:** standart ve strict RPF, ikisi de 29 geçti, 0 başarısız. Otomatik adres ekleme sırasında 0 UDP kaybı.
- **NOT VERIFIED:** Debian, Fedora, diğer Ubuntu sürümleri, aarch64, etkileşimli Polkit penceresi, gerçek GNOME'da arayüz/tepsi, gerçek VINN cihazı. Bağımsız inceleme yapılmadı. Bölüm 8'deki açık riskler sürüyor.
- **Paket:** `dist/routelane_0.1.3_amd64.5AiQWk.deb` (`197562c`); denenen dosyanın aynısı. Günlükler yerelde `.superpowers/sdd/2026-12-25-rule-dns/vm/`.
- **Sonraki adım:** kota koruması (tasarım ve kullanıcı onayı).

## Önceki kayıt — site adını yalnız kuralın bağlantısına sorma (25 Aralık 2026)

- **Onay:** Kullanıcı 1. yaklaşımı ve dar DNS istisnasını onayladı. `AGENTS.md` ve `CLAUDE.md` istisnayı sınırlarıyla yazıyor.
- **Yapılan:** `routing.rule_dns` (varsayılan kapalı; config 4, IPC 5, runtime 3, journal 3 değişmedi). Root helper, yetkili profildeki kurallı site adlarını kuralın bağlantısına systemd-resolved'da route-only ad olarak ekler; makbuz `/run/routelane/rule-dns.json`. Çekirdek olayında ve 60 saniyede bir denetler. Etkinleştirmede ad yazılamazsa politika değişmez; yedeğe geçiş DNS'e bağlı değildir. Daemon adları aynı bağlantıdan çözer. Arayüzde anahtar, etkinleştirme açıklaması ve uyarı; `routelanectl status` satırı var.
- **Kod:** `src/backend/rule_dns.rs`, `src/dns/links.rs`; plan `docs/superpowers/plans/2026-12-25-rule-dns.md`.
- **Kanıt (yalnız rootless):** `cargo test --all-targets` 766 geçti, 0 başarısız, 5 atlandı; GTK smoke, iki Clippy kümesi, fmt temiz. systemd-resolved çağrıları sahte bir D-Bus sunucusuna karşı sınandı; bu makinenin gerçek servisi yalnız okundu.
- **NOT VERIFIED:** gerçek systemd-resolved'a yazma, NetworkManager'ın adları silmesi ve geri ekleme süresi, `UsePrimary` altında DNS sorgusu, helper sandbox'ı. Bunun betiği `tests/root/rule_dns_acceptance.sh` yazıldı, hiç çalıştırılmadı. Bağımsız inceleme yapılmadı.
- **Bilinen sınırlar:** kuralın bağlantısı yokken ad diğerine sorulur; tarayıcının güvenli DNS'i kapsam dışıdır; temizlikten sonra bağlantının “varsayılan DNS” değeri aynı değerle açıkça ayarlı kalır; yanıt vermeyen systemd-resolved helper kilidini çağrı başına en çok 2 saniye tutabilir.
- **Sonraki adım:** Tek kullanımlık VM onayı (güvenlik düzeltmeleri, otomatik adresler ve bu özellik birlikte), sonra paket. Ardından kota koruması.

## Önceki kayıt — DNS sızıntısı tasarımı (25 Aralık 2026)

- **Bulgu:** Canlı makinede, kuralı VINN olan 24 adın 22'sinin DNS yanıtı Ethernet'ten geldi. VINN hattının “Bağlantı kesilirse” ayarı “Ana bağlantıyı kullan” ve yedeği Ethernet; kesintide trafik de Ethernet'e geçer.
- **Tasarım taslağı:** `docs/superpowers/specs/2026-12-25-rule-dns-design.md`. Kullanıcı onayı bekliyor; kod yazılmadı. “Sistem DNS'ine dokunma” değişmezine dar bir istisna ister; onaysız uygulanamaz.
- **Bekleyen ayrı onay:** güvenlik düzeltmeleri ve otomatik adresler için tek kullanımlık VM.
- **Sonraki adım:** Onaylanırsa uygulama planı ve önce başarısız olan testler. Ardından kota koruması.

## Önceki kayıt — güvenlik incelemesi ve kalıcı kurallar (25 Aralık 2026)

Kapsam: root helper'ın bütün D-Bus yöntemleri ve çağıranları, günlük ve yapılandırma dosyaları, süreç devralma, kullanıcı soketi, dışarıdan gelen metinler, servis/paket dosyaları, bağımlılıklar. Bağımsız inceleme yapılmadı; bu kayıt “hiç açık kalmadı” anlamına gelmez.

**Kapatılanlar** (her birinin testi önce başarısız oldu; servis kısıtları, dosya grubu ve kabul betiği hariç):

- **Başkasının kuralları görünüyordu:** `Inspect` parola istemez ve her yerel kullanıcıya tüm planı (site adresleri, uygulama kuralları) veriyordu. Artık kurallar yalnız yetkinin sahibine ve root'a gösterilir (`InspectResponse::visible_to`); diğerleri kuralsız ama kendi içinde tutarlı bir yanıt alır, yetkili kapatma çalışmaya devam eder. `RuntimeChanged` yayını yalnız nesil ve durum taşır.
- **Yedeğe geçiş geciktirilebiliyordu:** Parolasız çağrılar sınırsız sıraya girip helper kilidini tutabiliyordu. Her kullanıcının aynı anda tek çağrısı işlenir (`caller_turn`).
- **`ExtendAddresses` sahibini geç denetliyordu:** Yabancı kullanıcı ağ okuması yaptırıp izleyiciyi uyandırabiliyordu. Sahiplik artık istek çözümlenmeden önce denetlenir.
- **Süreç devralma:** Helper, sürecin çağırana ait olduğuna bakmıyordu; yetkili bir istek başka kullanıcının veya sistemin sürecini taşıyabiliyordu. Dört UID'nin hepsi çağıranınki olmalı. Uygulama cgroup'unun grubu root'ta kalır.
- **Dış metin:** Bağlantı adı bildirimlere biçimlendirme, profil adları terminale denetim kodu sokabiliyordu; ikisi de etkisizleştirilir.
- **`serde_json` 1.0.157:** RUSTSEC-2026-0649/0650/0659. Gerekli özellikler kapalı olduğundan RouteLane'de ulaşılamıyordu.
- **Helper servisi:** `LockPersonality`, `MemoryDenyWriteExecute`, `RestrictRealtime`, `RestrictSUIDSGID`, `SystemCallArchitectures=native`.

**Kalıcı kural:** `AGENTS.md` “Permanent Security Rules”; `tests/security_contract.rs` yeni bir helper yönteminin gözden geçirilmeden eklenmesini engeller; `.github/workflows/security.yml` her değişiklikte ve haftalık `cargo audit` çalıştırır (henüz push edilmedi, CI'da çalışmadı).

**Açık kalanlar:**

- Otomatik adres eklemede helper, adresin gerçekten o siteye ait olduğunu doğrulayamaz (kullanıcının kabul ettiği A seçeneği, varsayılan kapalı).
- §8'deki çekirdek riskleri bu incelemede yeniden sınanmadı.
- `glib` 0.16 (RUSTSEC-2024-0429) GTK sürümüne kilitli; etkilenen `VariantStrIter` kullanılmıyor. `proc-macro-error`, `zvariant`, `zvariant_derive`, `zbus_names` artık ayrı paket olarak sürdürülmüyor; bilinen açıkları yok. İleride zbus 6'ya geçiş gerekir.
- Helper bütün root yeteneklerine sahip; `CapabilityBoundingSet` ancak VM'de denenerek daraltılmalı.

**Yerel doğrulama:** 741 test geçti, 4 atlandı; izole GTK, biçim ve iki özellik kümesinde Clippy geçti. Bağımlılıklar RustSec listesiyle yerelde karşılaştırıldı (`cargo audit` kurulu değil).
**NOT VERIFIED:** gerçek D-Bus/Polkit, gerçek çekirdek, ek servis kısıtları altında kural yazma. `tests/root/system_bus_acceptance.sh` yabancı kullanıcı denetimleriyle genişletildi, çalıştırılmadı.
**Sonraki adım:** Kullanıcı onaylarsa tek kullanımlık VM'de kabul betiği ve kök testleri; geçmeden paket vermeyin.

## Önceki kayıt — sitelerin yeni adresleri otomatik eklenir (25 Aralık 2026)

Tasarım ve kabul edilen risk: `docs/superpowers/specs/2026-12-25-automatic-addresses-design.md`. Sınırı kullanıcı onayladı (A seçeneği).

- **Ne yapar:** Kurallar sayfasındaki anahtar (`routing.automatic_addresses`, varsayılan kapalı) açılıp profil bir kez onaylanınca, Yönlendir/Doğrudan kuralı olan sitelerin yeni genel adresleri aynı kurala sorulmadan eklenir. Engelleme kuralları genişletilmez. Olaylar sayfasında görünür; eklenemeyen adres için uyarı sürer.
- **Yetki sınırı:** Yeni `Helper2.ExtendAddresses` Polkit sormaz; bunun yerine çağıranın onayı veren kullanıcı olmasını, onaylı profilde ayarın açık olmasını, `Armed` durumunu ve beklenen nesli ister. Kural başına 64, toplam 512 adres; iki ekleme arası en az 30 saniye. Eklenenler günlükte `RuntimeRecord.extended` içinde ayrı durur; `policy_hash` ve yetki değişmez.
- **Kesintisiz değişim:** Olağan geçişin geçici koruması yönetilen trafiği kısa süre reddeder. Yalnız adres eklenirken nft tablosu korumasız, tek atomik yığınla değişir (`KernelRunner::swap_rules`). Başka her geçiş eskisi gibidir.
- **Birlikte düzeltilen hata:** Yedeğe geçiş gibi helper'ın kendi yaptığı nesil değişiklikleri arayüzde “yeniden uygulanmalı” gösteriyordu; aynı yetki altındaki nesil artık benimsenir (`UiSession::accept_status`).
- **Sürümler:** Yapılandırma şeması 4, IPC 5, helper protokolü 3 ve günlük 3 aynı kaldı; kapalı ayar hiç yazılmaz, eski profillerin özeti değişmez.
- **Yerel doğrulama:** 729 test geçti, 4 atlandı; izole GTK, özel D-Bus NetworkManager, biçim ve iki özellik kümesinde Clippy geçti. Bağımsız inceleme yapılmadı.
- **NOT VERIFIED:** Gerçek çekirdekte atomik değişim ve canlı oturumların kesilmemesi, gerçek D-Bus çağrısı, kurulu daemon. Kök senaryosu hazır ama çalıştırılmadı: `automatic_addresses_join_a_site_without_interrupting_traffic`.
- **Sonraki adım:** Kullanıcı ayrıca onaylarsa tek kullanımlık `routelane-test-*` VM'de bu senaryoyu ve mevcut kök testlerini çalıştırın; geçmeden bu commit'ten paket vermeyin. Ardından kota koruması.

## Önceki kayıt — simge, grafikler ve tepsi menüsü (25 Aralık 2026)

- **Simge:** RouteLane'in kendi simgesi `data/icons/hicolor` altında; deb ve rpm kurar. Tepside üç hâl var: açık, kapalı, sorun. Hata ayıklama derlemesi simgeleri depodan okur.
- **Grafikler:** `src/ui/charts.rs`. Değer ekseni, yuvarlak üstlü ince çubuklar, günlük pay çizgisi ve gösterge, fareyle gün/saniye ayrıntısı; canlı hızda en yeni örnek hep sağda. Renkler açık ve koyu zeminde renk körlüğü denetiminden geçti; sistem vurgu rengi bilerek kullanılmaz (bazı dağıtımlarda turuncu). Bağlantı satırlarında tür simgesi ve son 7 günün çubukları.
- **Tepsi:** Durum ve çıkış, aç/kapat, bağlantılar (dörtten fazlası alt menüde), Site denetle, Kural ekle, pencere, çıkış. Açık bir pencerenin üstüne ikinci pencere açılmaz.
- **Yerel doğrulama:** Testler, açık ve koyu temada izole GTK, biçim ve iki özellik kümesinde Clippy geçti. İki GTK testi aynı anda çalıştırılamaz (8081 bağlantı noktası çakışır). Tepsi menüsü gerçek panelde NOT VERIFIED.
- **Karar (kullanıcı):** Kuralı olan sitelerin yeni adresleri, yönlendirme açılırken verilen tek onaydan sonra sorulmadan eklenebilir. `*.site.com` bu kararın dışındadır.

## Önceki kayıt — “Site denetle” (25 Aralık 2026)

Kullanıcı önerilen özellikleri sırayla istedi: (1) bu araç, (2) adreslerin kendiliğinden güncellenmesi ve `*.site.com` kuralları, (3) kota koruması.

- **Ne yapar:** Bir site adı, IP adresi veya yapıştırılan bağlantı için yeni bağlantıların hangi hattan çıktığını, bunu hangi kuralın belirlediğini ve bağlantıların DNS sunucularının farklı yanıt verip vermediğini gösterir. Gerekirse “Kural ekle” (hedef dolu gelir) veya “Yeniden uygula” (önizlemeyle) sunar. Kurallar sayfası, ana menü, Ctrl+K ve `routelanectl explain <site> [--json]`.
- **Nasıl:** Yeni salt okunur `ExplainDestination` isteği. `src/backend/destination.rs` etkin planı çekirdek zincirinin sırasıyla değerlendirir ve kural üreticisinin kendi yardımcılarını kullanır; sıra değişirse ikisi birlikte değişmelidir. Bağlantı başına DNS, systemd-resolved'ın `ResolveHostname` çağrısıyla sorulur (`src/dns/resolved.rs`); yoksa bu bölüm boş kalır.
- **Değişmeyenler:** IPC sürümü 5 (eklemeli istek; eski daemon yalnız bu isteği reddeder), helper protokolü, yetkiler, çekirdek politikası, yapılandırma şeması.
- **Sınır:** Uygulama atamaları hedefe değil programa bağlı olduğundan sonuca katılmaz (pencerede yazar). Sitenin açıldığını göstermez. Sonuç plandan hesaplanır, paket gönderilmez.
- **Yerel doğrulama:** Test, izole GTK, özel D-Bus NetworkManager, biçim ve iki özellik kümesinde Clippy geçti. Bağlantı başına DNS bu makinede salt okunur denendi. Kurulu daemon ile gerçek oturum NOT VERIFIED; bağımsız inceleme yapılmadı.
- **Sonraki adım:** Kendiliğinden adres güncellemesi, kullanıcının her adresi onayladığı bugünkü sınırı değiştirir; kod yazmadan önce tasarımına kullanıcı karar vermelidir.

## Önceki kayıt — sürekli gelen DNS uyarısı (25 Aralık 2026)

Kullanıcı 0.1.3'ü kurdu; “DNS adresleri değişti” uyarısı her yeniden uygulamadan sonra geri geliyordu. Commit atılmadı.

- **Kök neden:** `check_domain_answers` bütün alan adlarının yanıtını tek özetle karşılaştırıyordu; bir adresin eksilmesi bile uyarı üretip durumu `Degraded` yapıyordu. Tetikleyici tek alan adıydı: iki bağlantının DNS sunucusu ona farklı yanıt veriyor (biri engelleme sayfası) ve sistem çözümleyicisi ikisi arasında geçiş yapıyor.
- **Düzeltme:** Uyarı yalnız etkin planın istenen bağlantıya göndermediği yeni adreste çıkar (`KernelPlan::unrouted_domain_addresses`), alan adını gösterir (`Diagnostic.domains`, eski istemcilerle uyumlu isteğe bağlı alan) ve sağlık durumunu değiştirmez. IPC ve helper sürümleri, onaylanan adresler ve çekirdek politikası değişmedi.
- **Paketleme:** Silinmiş `Cargo.lock` git'teki halinden geri kondu, yalnız RouteLane sürümü 0.1.3 yapıldı.
- **Görülen adresler (kullanıcı onayladı):** Yeniden uygulama önizlemesi, son uygulamadan beri aynı alan adları için görülen genel (public) adresleri de içerir (`src/daemon/observed.rs`). Adresler yalnız bellekte, alan adı başına en çok 32; özel/yerel yanıtlar saklanmaz; yönlendirme kapatılınca unutulur. Kendiliğinden hiçbir şey uygulanmaz: onay yine önizlemenin `policy_hash` değerine bağlıdır.
- **Sınır:** DNS engelleme sayfasının adresini verdiğinde site yine açılmaz; bu RouteLane'in çözdüğü bir konu değildir.
- **Yerel doğrulama:** 691 test geçti, 4 atlandı; izole GTK, özel D-Bus NetworkManager, biçim ve iki özellik kümesinde Clippy geçti. Yeni daemon kurulup gerçek oturumda denenmedi: NOT VERIFIED.

## Önceki kayıt — durum takibi düzeltmeleri (24 Aralık 2026)

Kullanıcının onayıyla denetimin üç açık bulgusu aynı çalışma ağacında düzeltildi; commit atılmadı. Her biri önce başarısız olan testle yazıldı. IPC, helper protokolü ve günlük şeması değişmedi.

- **Geri alınan uygulama:** Daemon, helper'ın geri yüklediği politikayı (yeni nesil numarasıyla) hemen benimser. Etkin profil bilgisi kaybolmaz, yeniden deneme `stale expected generation` ile reddedilmez; hata mesajı görünür kalır.
- **Başarısız temizlik:** Helper çalışma zamanı yetkisini sahiplik kanıtı ve günlük yazımından sonra, ilk kaynak değişikliğinden önce geri çeker (`revoke_runtime`). Reddedilen temizlik otomatik geçişi durdurmaz.
- **Dışarıdan temizlenen helper:** `RuntimeChanged` yalnız “bir şey değişti” sayılır; doğru kaynak, işlem kilidi altında okunan `Inspect`'tir. Nesli 0'a veya daha küçüğe dönen helper benimsenir. Duyuru kaçarsa sonraki `GetStatus` fark eder. Plansız kalan kaynaklar `DAEMON_ORPHANED_RESOURCES` olarak bildirilir ve rehberli kurtarma açılır.
- **Yerel doğrulama:** 683 test geçti, 4 atlandı; izole GTK ve özel D-Bus NetworkManager testleri, biçim ve iki özellik kümesinde Clippy geçti; root testi yalnız derlendi. Gerçek helper, D-Bus, Polkit ve çekirdek davranışı NOT VERIFIED. Bağımsız inceleme yapılmadı.
- **Sonraki adım:** Onaylı, tek kullanımlık VM'de: etkinken başka bir istemciyle `Cleanup` çağırıp arayüzün kapalıya döndüğünü; tabloya yabancı kural ekleyip reddedilen kapatmadan sonra yedeğe geçişin sürdüğünü sınayın.

## Önceki kayıt — arayüzün yeniden düzenlenmesi (24 Aralık 2026)

Kullanıcının isteğiyle aynı çalışma ağacında yapıldı; commit atılmadı. Yerel Adwaita görünümü, sabitlenmiş GTK sürümleri, önizleme ve onay akışı korundu. Arka uç, IPC ve yapılandırma şeması değişmedi.

- **Gezinme:** Sade, ortalanmış sekmeler. Dar pencerede simge ve ad, büyük metinde yer kalmazsa yalnız simge. Yeni kısayollar: F5 yeniler, Alt+1…5 bölüm değiştirir.
- **Formlar:** Başlık çubuğunda ne düzenlendiği, İptal ve Kaydet. Seçim listeleri “(None)” yerine yönlendirme metniyle başlar; tek bağlantı varsa önceden seçilir. Ağ arayüzleri türüyle listelenir (Ethernet, Wi-Fi, mobil, USB, VPN, sanal), `lo` gösterilmez, ad önerilir.
- **Genel Bakış:** Dikkat gerektirenler en üstte; bağlantı satırında kısa durum ve kayıtlı atamalar.
- **Bağlantılar:** Satırda kayıtlı rol; ana bağlantı, yedek sırası, otomatik geçiş ve kapsam tek grupta. Sistem önceliği tek satır ve yalnız geçerli işlem.
- **Kurallar/Uygulamalar:** Arama ve ekleme aynı satırda; satıra tıklamak düzenleyiciyi açar; boş sayfada tek belirgin adım.
- **Ayrıntı/Olaylar:** Grafikte yalnız günlük payı aşan kısım turuncu, tarihler okunur biçimde; olaylarda tür simgesi.
- **Metinler:** “Rota/hat/yardımcı/birincil” yerine “bağlantı/ana bağlantı/yedek”. `Direct` kuralları listede artık yanlışlıkla “Normal sistem bağlantısı” değil, “Ana bağlantıyı kullan”.
- **Ortak stil:** `src/ui/style.rs`.
- **Yerel doğrulama:** 676 test geçti, 4 atlandı; izole GTK testi açık, koyu ve büyük metin çeşitlerinde, özel D-Bus NetworkManager testi ve biçim denetimi geçti; iki özellik kümesinde Clippy ve root testi derlemesi temiz (root testi çalıştırılmadı).
- **NOT VERIFIED:** Gerçek masaüstü oturumu, ekran okuyucu, yüksek karşıtlık, Ubuntu 22.04'ün GTK 4.6/libadwaita 1.1 sürümleri. Bağımsız inceleme yapılmadı.
- **Sonraki adım:** Kullanıcının ekranları gerçek oturumda değerlendirmesi; sonra aşağıdaki kaydın VM adımı.

## Önceki kayıt — denetimin yüksek öncelikli düzeltmeleri (24 Aralık 2026)

Aşağıdaki "Etkin profil ve yönlendirme düzeltmeleri" bölümünün üstüne, aynı çalışma ağacında yapıldı; commit atılmadı. Her madde önce başarısız olan bir regresyon testiyle yazıldı.

- **Uygulama cgroup'ları:** Etkinleştirme, yalnız derlenen plandakileri değil profildeki bütün etkin uygulama kurallarını hazırlar. Yenileme cgroup oluşturmaz; hattı sonradan dönen kural bu yüzden önceden hazır olmalıdır.
- **`ApplicationBlockConflict`:** Hatların o anki durumundan bağımsız, profil üzerinde denetlenir (`check_application_blocks`): önizlemede (`DAEMON_APPLICATION_BLOCK_CONFLICT`) ve etkinleştirmede. Yenileme bu denetimi yapmaz; etkin bir politika çakışma yüzünden yedeğe geçişi durdurmaz.
- **Günlük:** Başarısız veya yarıda kalan otomatik geçiş çalışma zamanı kaydını günlükte korur.
- **Durum okuma:** `runtime_status` ve `degrade_runtime` günlüğü yeniden oynatmaz; kurtarma yalnız bekleme süreli yenilemede veya yetkili çağrıda olur. Yeniden başlayan helper'ın çekirdek kanıtı, önce `Inspect` çağrılsa da atlanmaz (`adopted_unproven`), dolayısıyla `NeedsReauthorization` artık gerçekten oluşabilir.
- **`UsePrimary`:** Hat olmayan arayüzlerin çekirdekçe oluşturulan IPv4/IPv6 alt ağları da yerel kalır. Başka yazılımın eklediği bağlantı rotaları (ör. VPN'in `0.0.0.0/1` rotası) sayılmaz. Bu ağlar değişince (ör. yeni köprü) `UsePrimary` planı yeniden uygulanır.
- **Arayüz:** Dosyadaki profil daemon kopyasından farklıysa ilk anlık görüntüde ezilmez. Başka istemcinin değişikliği yalnız profil önceki daemon kopyasıyla aynıysa alınır.
- **Yerel doğrulama:** 668 test geçti, 4 atlandı; izole GTK ve özel D-Bus NetworkManager testleri geçti; biçim, iki özellik kümesinde Clippy ve root testi derlemesi temiz. Gerçek çekirdek, nft, cgroup ve Polkit davranışı NOT VERIFIED. Bağımsız inceleme yapılmadı.
- **Açık:** Denetimin orta ve düşük öncelikli bulguları (üçü yukarıdaki kayıtta düzeltildi). Önizleme IPv6 bağlı ağları için uyarı üretmez, çünkü `ip -6` çıktısında `scope` yoktur.
- **Sonraki adım:** Onaylı, tek kullanımlık VM'de hattı kapalıyken etkinleştirilen uygulama kuralını ve `UsePrimary` ile köprü erişimini sınayın.

## Etkin profil ve yönlendirme düzeltmeleri (24 Aralık 2026)

- **Birlikte yükseltin:** GTK, CLI ve daemon IPC 5 kullanır. Helper çalışma zamanı protokolü 3, yeni yöntem `Helper2.ActivatePreviewed`. Eski helper'a sessiz dönüş yok. Kurulum veya çalışan servis değişikliği yapılmadı.
- **DNS:** Daemon önizlemedeki adresleri en fazla 120 saniye saklar; yetki sonrasında helper yerel ağ etkisini yeniden doğrular. Etkin alan adlarını daemon her kontrol bitiminden 60 saniye sonra yeniden çözer. Adresler değişirse Genel Bakış → Yeniden uygula. Otomatik yetki genişletme, tarayıcı DoH takibi veya site erişim garantisi yok. Yeniden başlatmada aynı profil kimliği tek başına yeterli değil.
- **Plan:** Uygulama seçimi hedef yönlendirmesinden önce gelir; etkili açık engeller korunur. Kısmen çakışan sıra belirsizse plan reddedilir. Hat işaretleri aynı çalışma zamanı içinde yeniden kullanılmaz; temizlik bu geçmişi sıfırlar. Süreç grupları yalnız doğrulanan plandan hazırlanır.
- **İşletim ve arayüz:** NetworkManager yazma niyeti gönderim öncesinde kaydedilir; belirsiz sonuçta delil korunur. Geri alma sonucu yalnız doğrulandıysa gösterilir. RX/TX sıfırlamaları ayrıdır. Olay ve kullanım hataları ayrıldı, eski arayüz verileri gizlenir. Sağlık yerel yönlendirmeyi ifade eder.
- **Yerel doğrulama:** 658 test geçti, 4 atlandı. Ayrıca izole GTK ve özel D-Bus NetworkManager testleri geçti. Biçim, iki özellik kümesinde Clippy ve root entegrasyon testi derlemesi temiz. Ayrıcalıklı testler çalıştırılmadı.
- **Açık doğrulama:** Tek kullanımlık, izinli VM'de gerçek Polkit onayı sırasında ağ değişimi, Ethernet/VINN geçişi, yerel ağa erişim ve etkin UDP akışını sınayın. Geçiş koruması yönetilen akışları kısa süreli kesebilir; güvenlik kapsamı gevşetilmedi. Ana makinede test için global nftables/conntrack temizliği yapmayın.

## Önceki kayıt — arayüz incelemesinin kalan işleri (12 Kasım 2026)

- Kullanıcı `/sous-chef:fire` ile "önerdiğin şekilde bütün düzeltmeleri yap" dedi; iki Codex bileti, baş aşçı satır satır inceleme ve yerel doğrulama:
  - `3517e2b` tasarımı koruyan düzeltmeler: onaylarda başlık, geri alınabilir işlemler `suggested-action` (yönlendirme etkinleştirme, uygulama taşıma, kapsam/ana bağlantı, dil yeniden başlatma), silme/temizleme/artık kurtarma/sistem ana hattı `destructive-action`; `AdwStatusPage` boş durumlar; olaylarda teknik kod "Teknik ayrıntılar" altında; bağlantı yokken düzenleyicide not; kota çubuğu ve grafik renkleri temadan; ayrıntı penceresinde başlık çubuğu. Form hata satırına baştan bir satırlık yer ayrıldı (açık pencere daha büyük minimuma güvenilir biçimde büyümüyor).
  - `22e4ac1` görünümü değiştiren iki iş (ayrı commit, tek başına geri alınabilir): durum kartı kalktı; başlık çubuğunda solda yönlendirme düğmesi (yalnız Etkinleştir mavi), ortada "RouteLane / durum", sağda ana menü (Tercihler Ctrl+,, Klavye kısayolları Ctrl+?, Hakkında; F10). Durumdan farklı açıklama (yetkilendirme ipucu) sekmelerin üstünde ince satırda.
  - `dab152b` Bağlantılar satırında Düzenle/Sil satır menüsünde (iki bilette atlanmıştı); boş açıklama satırı gizleniyor.
- Doğrulama (`dab152b`): rootless 637 passed, 0 failed; GTK smoke açık/koyu/560×600/120 DPI, TR/EN, ekran görüntüleri incelendi; fmt, clippy iki özellik seti temiz. Gerçek GNOME oturumunda ekran okuyucu, yüksek kontrast ve gerçek pencere yöneticisinde form büyümesi NOT VERIFIED. Push yapılmadı.
- Rapor (özel): https://claude.ai/artifact/16LVRKQqvuXfu1Zjhm7L58

## Önceki kayıt — duyarlı düzen ve sabit liste başlıkları (12 Kasım 2026)

- Kullanıcı Genel Bakış'ı onayladı (Bağlantılar grubu kalıyor), Tercihler'in kapanma düzeltmesinin canlıda çalıştığını doğruladı ve tasarıma en az dokunan duyarlı düzen ile Kurallar/Uygulamalar'da sabit başlık istedi.
- `761cdf4`: sekmeler `AdwSqueezer` ile darda yalnız ikon; Kurallar/Uygulamalar'da Ekle + arama sabit, liste kendi kaydırıcısında (`list-scroll`; `ListViewState` buna bağlı); Bağlantılar'da 7 günlük yazı kırılıyor (360 px'e sığıyor); formlarda hata, İptal ve Kaydet altta sabit. Bağlantılar sayfası bütün olarak kaymaya devam ediyor.
- Doğrulama: rootless 631 passed, 0 failed; GTK smoke açık/koyu/560×600/120 DPI, TR/EN; yeni smoke kontrolleri RED→GREEN. Broadway açık pencereyi 360 px'e küçültemiyor; 360 px ölçülen minimumlarla ve 420 px taze pencereyle kanıtlandı.
- Kalan isteğe bağlı işler (raporda): üst durum kartı, ana menü, ayrıntı penceresi başlık çubuğu, onay renkleri, yazım, boş durumlar, Bağlantılar satır menüsü, Olaylar teknik kodu, boş bağlantı seçimi, grafik renkleri. Push yapılmadı.

## Önceki kayıt — GNOME HIG arayüz incelemesi, aşama 1: Genel Bakış (11 Kasım 2026)

- Kullanıcı bir UI/UX inceleme briefi verdi; rapor ve üç tasarım yaklaşımı: https://claude.ai/artifact/16LVRKQqvuXfu1Zjhm7L58 (özel). Kullanıcı **A: yerel Adwaita** yaklaşımını seçti.
- `76594b4` Tercihler penceresi ikinci açılıştan sonra X ile kapanmıyordu (yok edilmiş pencere yeniden gösteriliyordu); `hide_on_close`.
- `cd0f535` Genel Bakış A tasarımı: Yönlendirme (durum simgesi; etkinken IPv4/IPv6 ve uygulanan kapsam ayrı satır; kapalı/bilinmiyorken ayrıntılarda), Dikkat gerektirenler, Bağlantılar (sağlık, rol, şu an kullanımda, `QuotaBar`). `8db9fa9`'in kaldırdığı bağlantı özeti A maketinde olduğu için geri geldi; kullanıcı onayı bekleniyor.
- Smoke'a yalnız test kodu olarak ekran görüntüsü matrisi eklendi: `ROUTELANE_SMOKE_SCHEME=dark`, `ROUTELANE_SMOKE_SIZE=560x600`, `ROUTELANE_SMOKE_DPI=120` (GNOME Büyük metin). Broadway `gtk-xft-dpi` değerini -1 bırakıyor; bu Libadwaita'nın sp tabanlı `Clamp` genişliğini sıfırladığı için smoke artık 96 DPI ayarlıyor. İnceleme bulguları Y1 (Tercihler sıkışması) ve O7 (büyük metin) bu yüzden yanılgıydı, geri çekildi.
- Doğrulama (`cd0f535`): rootless 631 passed, 0 failed; GTK smoke açık/koyu/560×600/120 DPI, TR/EN geçti; fmt, clippy iki özellik seti temiz. Gerçek GNOME oturumunda ekran okuyucu ve yüksek kontrast NOT VERIFIED. Push yapılmadı.
- Ekran görüntüleri ve inceleme kopyası yerel: `.superpowers/sdd/2026-11-11-ui-review/`.

### Sonraki adım

Kullanıcı Genel Bakış'ı onaylarsa aşama 2: gezinme `ViewSwitcherTitle`/`ViewSwitcherBar` ile başlık çubuğunda, durum kartı yerine başlık çubuğunda ana eylem (önizleme/onay akışı aynen), düzenleyicilere başlık çubuğu ve kırpılmayan Kaydet, ana menü, onay renkleri. Ardından boş durumlar, Bağlantılar, Olaylar, grafik renkleri.

## Güncel kaynak değişikliği — sistem ana hattı ve sade Genel Bakış (11 Kasım 2026)

Kullanıcı, aşağıdaki manuel NetworkManager düzeltmesinin ürün üzerinden yapılmasını istedi. Birinci yaklaşım (seçici yönlendirmeyi koruyarak ayrı onaylı sistem önceliği işlemi) için **“Uygula”** dedi. Ayrıca Genel Bakış'tan Kısayollar/Bağlantılar'ın kaldırılmasını ve kullanım grafiği için **ikinci seçeneği, yalnız bağlantı detayını** seçti. Bu ikinci seçim routing'de `UsePrimary` seçimi değildir.

- Kaynakta tamamlandı: `src/system_primary/{mod,nm,tests}.rs`, `src/ui/system_primary.rs` ve Connections/Window/Tray bağlantıları. [Davranış ve sınırlar](system-primary.md). Kullanıcının commit isteğiyle `76594b4` üzerine `feat(network): add approved system-primary management and simplify overview` mesajıyla kaydediliyor; kesin hash için `rtk git log -1 --oneline` kullan. Push/kurulum bu işlemin kapsamında değil. `.superpowers/` kayıtları korunuyor.
- Bağlantılar'daki ayrı **Sistem ana hattı yap (IPv4)** işlemi gerçek OS varsayılanıyla seçilen hattı karşılaştırır. UUID, fiziksel kimlik, D-Bus nesne yolları/sahibi, ayar hash'leri ve saved/applied sürümleri onaya bağlıdır. Sadece seçilen NM profilinin IPv4 metriği yazılır; helper/daemon IPC, nft planner ve seçici yönlendirme sözleşmesi değişmez. Otomatik aktivasyon/failover/inspect bu mutasyonu çağırmaz.
- Native NM `Update2` kalıcı kayıt + profil sürümüyle; `Reapply` etkin sürüm + dış IP/rotaları koruma bayrağıyla çalışır. Yetki NM/Polkit'e aittir; shell/sudo/parola saklama yok. Özellik NM **1.44+** ve bağımsız Ethernet/Wi-Fi profilleri ister. Eski/başka yöneticide bu eylem açıkça kullanılamaz; mevcut yönlendirme özellikleri değişmez. Bağlantı kapalıysa otomatik açılmaz; VPN/yabancı policy route ve karmaşık default durumunda zorlamaz.
- `system-primary-v1.json`, XDG state/routelane altında özel/0600 sınırlı recovery kaydıdır. Başlangıçta metrik alanının yokluğu ile `-1` ayrılır. Her yazmadan önce niyet fsync edilir; süreçler arası lock vardır. Bilinmeyen geç yazma tamamlanmış gibi varsayılmaz: hedef değer gözlenmeden Undo verilemez. Restore yalnız kimlik/ilgili değerler/diğer ayarlar eşleşirse çalışır; yabancı değişiklikte durur. Kayıt olmadan eski manuel 50 ayarı otomatik sahiplenilmez.
- Görünür pencerede on saniyelik read-only denetim yapılır. Uyuşmazlık Genel Bakış dikkat alanında ve tepside görünür; başka araçla öncelik yarışı yapılmaz. Sistem değişimi sırasında GUI/tepsi apply, profil düzenleme, uygulama yönlendirme mutasyonları ve çıkış kilitlidir. Değişiklik RouteLane kapalıyken de kalır; kapatmak Undo değildir.
- Genel Bakış sadeleştirildi: listeler, kısayollar, kullanım grafiği/kota kartı kaldırıldı; durum, dikkat ve uygulanan kapsam kaldı. Grafik mevcut bağlantı detayında; tarih/tepe miktarı ve toplam arayüz trafiği açıklaması eklendi. Son 7 gün grafiğinde kalan dönem bütçesi geçmiş günlük limit gibi çizilmez. Yanlış arayüz/ID veya doğrulanamayan kullanım raporu güncel veri diye gösterilmez. [UI belgesi](overview-and-tray.md), güncel TR/EN ve dar görüntüler `docs/screenshots/overview-tray/`.

### Doğrulama ve açık kabul kapıları

- Rootless: `rtk cargo test --all-targets --no-fail-fast` **629 passed, 4 ignored**, 0 failed. Eski salt kaldırılmış Overview yardımcılarının testleri çıkarıldı; arayüz kimliği regresyonu `lane_detail`'a taşındı. Yeni testler stale onay/profil yolu, yabancı ayar, yarım/belirsiz yazma, duplicate, kayıt güvenliği ve Undo'yu kapsar.
- `scripts/run-gtk-smoke.sh`: TR/EN/dar görünüm, uygulama içi onay/iptal/çift tıklama/Undo ve Genel Bakış uyarısı. Ayrıca özel bus'ta gerçek zbus `Update2/Reapply` payload, sürüm, authorization ve preserve-external-IP bayrağı testleri. Script **system bus'ı da özel test bus'ına yönlendirir**; host NM/Polkit'e erişmez.
- Ayrı `local_networkmanager_readonly_observation` gerçek host Ethernet üzerinde PASS; yalnız GetSettings/GetAppliedConnection/topology, **yazma yok**. Fmt, her iki özellik setiyle Clippy `-D warnings`, release `--bins` ve diff-check temiz. Yerel kod incelemesi yapıldı; bağımsız inceleme iddiası yok.
- **NOT VERIFIED:** yeni kodla gerçek NetworkManager yazma/geri alma, etkileşimli Polkit, reboot sonrası pratik kabul ve Ubuntu/Debian/Fedora paket kabulü. Özel-bus fake testi gerçek trafik/Polkit kabulü değildir. Kernel root suite bu UI/NM değişikliği için çalıştırılmadı. Bu tur paket kurulmadı, servis/VM/ağ yeniden yapılandırılmadı; önceki onaylı manuel Ethernet metriği değiştirilmedi.
- **Suggested Skills / kesin devam:** mevcut kaynağı tekrar baştan yazma. İlk komutlar `rtk git status --short --branch`, `rtk proxy sed -n '1,110p' docs/handoff.md`, `rtk proxy sed -n '1,180p' docs/system-primary.md`. Hata varsa `systematic-debugging`; ek uygulamada TDD/`implement`, tamamlamadan önce `verification-before-completion`. Yeni yazma/Polkit kabulü için kullanıcıdan yetkili tek kullanımlık VM kapsamı alınmalı; host veya çalışan lab VM'leri deneme ortamı değildir. Kurulum/commit/push ayrı kullanıcı işlemidir.

## Son işlem — onaylı Ethernet varsayılan hat düzeltmesi (11 Kasım 2026)

- UI yenilemesi `606f5e9` (`feat(ui): refresh overview and tray menu`) ile commit edildi; push yapılmadı. Aşağıdaki işlem ürün kodu değişikliği değil, kullanıcının açık onayıyla bu çalışma istasyonunun NetworkManager bağlantı önceliğinin düzeltilmesidir.
- İlk kesintide Ethernet bağlantısızdı; NetworkManager kesme isteğini GNOME Shell PID'siyle `user-requested` olarak kaydetmişti. Kullanıcı Ethernet'i yeniden açtıktan sonra bile intranet erişimi yoktu: varsayılan VINN metriği 113, Ethernet 114 idi. Verilen intranet hedefinde normal ping başarısızken Ethernet'e bağlı ping başarılı oldu. Bu, önceki genel HTTPS ve lab pinglerinin bütün intraneti doğrulamadığını gösterdi.
- Kullanıcının ikinci açık onayıyla yalnız `Wired connection 1` / `enp128s31f6` / UUID `d87b93c5-820a-35f4-9a1a-28c6bfcc2949` profilinin **`ipv4.route-metric` değeri `-1` → `50`** yapıldı. `nmcli device reapply enp128s31f6` başarılı; bağlantı kapatılıp açılmadı. Profilde kalıcı 50 ve ana tabloda Ethernet varsayılan 50 / VINN varsayılan 113 doğrulandı.
- RouteLane etkin, `Armed`, `PreserveSystem` kaldı; etkin profil/nesil 3 ve politika hash'i değişmedi. Ethernet ve VINN `Healthy`; toplam `Degraded`, kayıtlı eski Multipass arayüzü `mpqemubr0` bulunamadığından sürüyor. Bu ayrı kayıt değiştirilmedi. VINN işareti `0x524c0001` hâlâ tablo 20000 üzerinden VINN'i seçiyor.
- Canlı doğrulama: kullanıcının intranet IP'si `10.151.38.242` normal rotayla artık Ethernet'e gidiyor, **3/3 ping, %0 kayıp**. Normal `https://example.com/` isteği Ethernet kaynak adresiyle **HTTP 200**; VINN'e bağlı `https://1.1.1.1/cdn-cgi/trace` **HTTP 200**; çalışan lab VM'si için **2/2 ping**. Kurumsal DNS sunucusuna giden rota da Ethernet. Belirli intranet web adresi verilmedi; tüm siteler veya uygulama protokolleri test edilmiş sayılmaz.
- VINN profili, IPv6/DNS ayarları, RouteLane kuralları, firewall, sysctl, servisler ve VM'ler değiştirilmedi. Kaynak kodu/paket değişmedi; bu ağ işlemi için commit yapılmadı. Devir kaydı güncellendi; `.superpowers/` untracked kayıtlarına dokunulmadı.
- **Geri alma yalnız kullanıcı isterse:** `rtk proxy nmcli connection modify d87b93c5-820a-35f4-9a1a-28c6bfcc2949 ipv4.route-metric -1`, ardından `rtk proxy nmcli device reapply enp128s31f6`. Bu komutlar yalnız önceki otomatik öncelik ayarını geri getirir; otomatik hesaplanan canlı metriğin sayısal değerini garanti etmez. Şu an geri alma yapılmadı.
- **Suggested Skills / devam:** hedef erişimi yine bozulursa `systematic-debugging` ile tam URL/IP üzerinde aynı normal/arayüze bağlı karşılaştırmayı yap; başarı iddiası öncesi `verification-before-completion` kullan. İlk salt okunur kontrol: `rtk proxy ip -4 route show table main`, ardından `rtk proxy /usr/bin/routelanectl status --json`. Sırf bu testler için çalışan lab VM'lerini veya kuralları kapatma; yeni hedefte DNS ve servis erişimini ayrıca ölç.

## Güncel hafıza kontrol noktası — 11 Kasım 2026

Kullanıcı önce son yapılanları kaydetmeyi, ardından Genel Bakış ekranı ve tepsi menüsünün yenilenmesini istedi; önerileri “Uygundur … güncelle” diyerek onayladı. UI yenilemesi kaynakta tamamlandı ve aşağıdaki kontrollerden geçti. Kurulum/servis değişikliği yapılmadı. Aşağıdaki eski yarım-görev notlarından uygulamayı yeniden başlatma.

### Doğrulanan depo durumu

- Başlangıçta HEAD `3cf41f1`, dal `main...origin/main` **18 commit ileride**; izlenen dosyalar temiz, `.superpowers/` untracked idi. UI dosyaları, README, `.gitignore`, bu devir belgesi, yeni davranış belgesi ve dört ekran görüntüsü kullanıcının commit isteği kapsamında `feat(ui): refresh overview and tray menu` mesajıyla tek commit olarak kaydediliyor. Kesin hash için `rtk git log -1 --oneline` kullan. Push/kurulum yapılmadı. Scratch kayıtlarını silme/stage etme.
- Seçici yönlendirme planı Task 1–10, kullanım/kota/olay Plan 1 ve sonraki denetim düzeltmeleri tamamlanmış. Ekim'deki “Task 3 in_progress”, “plan onay bekliyor” ve Snap testi başarısız kayıtları tarihsel; güncel devam noktası değiller. Geçmiş hash'ler 9 Kasım tarihçe yeniden yazımı nedeniyle değişmiş; eski hash yerine Git ve defterlerdeki eşlemeyi kullan.
- Kaynaktaki sürümler: Config/desired schema **4**, daemon IPC **4**, runtime activation **3**, journal **3**. `Cargo.toml` MSRV **1.87**; MSRV yükseltmesi ayrı kullanıcı kararıdır.
- En son kayıtlı doğrulama: 11 Kasım `0bf1883` için rootless **608 passed / 0 failed**; Ubuntu 24.04 disposable VM'de standart/strict **26/26** root kabulü ve gerçek helper SIGKILL/yeniden başlatma senaryoları PASS. Kanıt ve sınırları `docs/selective-routing-verification.md`; bu hafıza turunda testler veya canlı ağ yeniden doğrulanmadı. Eski Snap testi sonradan düzeltildi; artık onu bilinen kırık baseline diye sunma.
- `9950eac` korumalı rollback, `0bf1883` kurtarması tamamlanamayan rollback'te yetkili exact cleanup, `1e91538` gerçek kernel çökme kabulünü içeriyor. Bağımsız inceleme yalnız `9950eac`'i kapsadı; `0bf1883` için bağımsız inceleme yapıldı deme. Strict-RPF sayaç hatası ölçüm kaynaklıydı; `bae6b0b` IPv4 alım sayacı ve geri dönüş sonrası değişim koşulunu düzeltti.
- Açık konu: UsePrimary geçici guard'ında mevcut sahipli UDP akışının nadiren EPERM alması **hipotez**, nftrace/sayaçla kök neden doğrulanmış değil. Bu yeni UI isteği onu düzeltme veya yeni VM oluşturma yetkisi vermez. Debian/Fedora/aarch64, etkileşimli Polkit ve CI'ın gerçek çalışması için eksik kabul kapılarını koru.

### Tamamlanan UI yenilemesi

- Davranış ve sınırlar: [Genel Bakış ve tepsi menüsü](overview-and-tray.md). Yeni TR/EN ve 420 piksel örnekleri `docs/screenshots/overview-tray/` altında; test verisidir, hostun gerçek yönlendirmesinin kanıtı değildir. `.gitignore` yalnız bu belge ve dört görüntü için dar istisnalar aldı; diğer scratch belgeleri açılmadı.
- `src/ui/overview.rs`: uygulanan kapsam ve doğrulanmış IPv4/IPv6 özeti görünür; ayrıntılar kapalı başlar. Bağlantı seçmeli en fazla yedi günlük grafik, görünür tarih/tepe miktarı ve yalnız etkin kota için yerel GTK progress bar. Seçim poll sırasında korunur. Kullanım raporu bağlantı kimliği ve arayüz adıyla eşleşir; bilinmeyen durumda eski veri güncel gösterilmez. Kısayollar ve bağlantı/olay ayrıntıları korunur.
- `src/ui/tray.rs`: sahipli, GTK içermeyen `TrayPresentation`, durum/kapsam/çıkış/yeniden yetkilendirme/sorun bilgisi. GTK güncellemeleri kanal üzerinden tepsi işçisine gider ve native menü yenilenir. İşçi GTK ana döngüsünü D-Bus'ta bekletmez.
- `src/ui/window.rs`: `Enable` ve `Disable` ayrı komutlar; tıklama anında tekrar kontrol, mevcut ana eylem/önizleme/onay/Polkit akışına geçiş, açık modal pencereyi öne getirme. Meşgulken yönlendirme eylemleri ve menüden çıkış kilitli. “Arayüzden çık” daemon yönlendirmesini kapatmaz; menü bunu açıklar.
- `src/ui/{shell,i18n}.rs`: tek kompakt durum kartı, kısa buton metni + tam erişilebilir etiket, TR/EN metinler; yinelenen durum altyazısı ve kullanılmayan eski başlık metinleri kaldırıldı. Yeni bağımlılık/IPC şeması/ayrıcalıklı komut yok.
- Kullanım hâlâ **toplam arayüz trafiği**; RouteLane'e özgü sayaç, gecikme veya paket kaybı değil. Kota dönemi yeni başlamışsa daemon daha az gün döndürebilir; gerçek tarih aralığı gösterilir, eksik veri uydurulmaz. Kullanım Plan 2 eklenmedi.

### Bu UI değişikliğinin doğrulaması

- Başlangıç köksüz suite: **608 passed**, 2 ignored. Son `rtk cargo test --all-targets --no-fail-fast`: **615 passed**, 2 ignored, 0 failed. Eklenen 7 köksüz test: arayüz kimliği eşleştirme ve tepsi durumu/eylem/scope/yetkilendirme sınırları.
- `rtk proxy bash scripts/run-gtk-smoke.sh`: özel D-Bus/Broadway oturumunda **1 passed**, TR/EN, 420 piksel ve var olan büyük yazı denetimi; grafik/kota seçimi, sayısal/tarih özeti, yüklenme/boş/bilinmeyen durum, çift tepsi tıklaması ve açık onayı atlayamama. Normal sandbox özel D-Bus soketine izin vermedi; test yalnız izole oturum için izinli çalıştırıldı. Ana ağ/servis değiştirilmedi.
- `rtk proxy cargo fmt --all -- --check`, Clippy `--all-targets` ve `--features root-integration` ile `-D warnings`, release `--bins` derlemesi, `git diff --check`: temiz. Diff standart ve onaylı istek bakımından yerel olarak kontrol edildi; bağımsız inceleme iddiası yok.
- Native tepsi menüsünün gerçek GNOME uzantısında görünümü, etkileşimli Polkit, canlı trafik ve dağıtımlar yeniden test edilmedi. Eski VM kabulünü bu UI değişikliğine aitmiş gibi sunma. Paket kurulmadı, servis yeniden başlatılmadı; kurulu uygulama henüz bu değişikliği içermez.

### Suggested Skills ve kesin devam noktası

UI işi için tekrar tasarım/Task 3 başlatma. Yeni bir hata raporunda `systematic-debugging`; kapsamlı yeni özellikte güncel `brainstorming` (7.0.1), onaylı kapsamı uygularken TDD/`implement`, son iddialardan önce `verification-before-completion`; devir kaydında `handoff` kullan. Kullanıcının tercihi bu dosyanın `/tmp` yerine kalıcı kayıt olmasıdır.

İlk komut: `rtk git status --short --branch`; ardından `rtk proxy sed -n '1,100p' docs/handoff.md` ve `rtk proxy sed -n '1,160p' docs/overview-and-tray.md`. Kullanıcı isterse push/paketleme/kurulum ayrı adımdır. Host paket/servis/ağ ve mevcut kullanıcı lab VM'leri bu işte değişmeden kalmalı; açık UsePrimary UDP hipotezi ayrı yetki ve kanıt gerektirir.

## Önceki kayıt — korumalı geri alma, strict-RPF ve yeni arayüz (11 Kasım 2026)

- Denetim planı Görev 9–10, kullanıcının onayladığı tek kullanımlık VM `routelane-test-u2404-20261111` (Ubuntu 24.04 x86_64) ile tamamlandı; VM iş sonunda silindi. Defter: `.superpowers/sdd/2026-11-10-audit-fixes/progress.md`.
- Görev 9 (E5) `9950eac`: geri alma önce yalnız korumadan oluşan belgeyle tabloyu atomik değiştirir, sonra kuralları/rotaları kurar, en son sahipli kural setini geri yükler. Çökme için `RestoreGuard` evresi (parmak izi journal'daki aktif plandan hesaplanır; journal 3 değişmedi). Gerçek kernel: eski kodla RED (`managed destination escaped … 10.10.2.2`), yeni kodla PASS.
- Bağımsız inceleme (Fable 5.2, ayrı bağlam) yalnız `9950eac`'i kapsadı: 0 Critical, 2 Important, 5 Minor. `0bf1883` bağımsız incelenmedi (rootless testler + gerçek kernel senaryosu). I1 düzeltildi `0bf1883`: geri alma hiç tamamlanamazsa yetkili `Cleanup`, kurtarmanın tam sahiplik kanıtı geçerse journal'daki planların kaynaklarını kaldırır; kanıt yoksa hiçbir şeye dokunmaz. I2 için eksik çökme penceresi testleri eklendi; gerçek kernel'de helper geri alma ortasında `SIGKILL` ile öldürüldü: koruma tuttu, yeni helper gerçek nft dökümünü sınıflandırıp nesil 1'i geri getirdi; geri alınamayan durumda (hat bağlantısı düştü) yetkili `Cleanup` sahip olunan her şeyi kaldırdı (standart + strict PASS). M1, M3, M4 defterde ertelendi.
- Görev 10 (E6) `bae6b0b`: aralıklı strict-RPF hatası ürün değil ölçüm hatasıydı; sink'in çerçeve sayacı IPv6 link-local trafiğini (RS/MLD) sayıyordu (tanı derlemesi: fazlalık tam olarak `Ip6InReceives`, IPv4 sayaçları sabit). Sayaç artık sink namespace'inin IPv4 `Ip InReceives` değeri. Ayrıca `runtime_refresh` hız eşiği (`exchanges > 20`) geri dönüş sonrası en az 5 değişim şartına çevrildi.
- Kanıt (11 Kasım, son ikililer root `1293f433…`, helper `cd977b5a…`, `.deb` `0bf1883`'ten): tam root suite standart ve strict 26/26; system-bus + Polkit kabulü PASS; yavaş (5 s) Polkit kararı eşzamanlı `Inspect`'i bloklamıyor (0,13 s). Ayrıntı `docs/selective-routing-verification.md`.
- **Yeni açık bulgu (hipotez, doğrulanmadı):** `UsePrimary` modunda geçici koruma geniş `reject` uygular ve kurulu oturumları ayırmaz (`preserve_unmanaged_sessions` yalnız sahipli kural setinde); çalışma zamanı geçişinin koruma aralığında kurulu her yerel olmayan akışın, örneğin bir yedek UDP akışının paketi reddedilebilir (`send` → `EPERM`; 15 koşuda 1). İkinci aday egress "sahipli işaret → drop" kuralı; `nftrace` kanıtı yok. TCP yeniden gönderimle sürer. "Mevcut yedek akışlar koparılmaz" kuralıyla çelişebilir; koruma sayaçlı kernel kanıtı ve tasarım kararı gerekir.
- Arayüz `acd3023` (kullanıcı isteği, advisor danışılarak; Codex bileti, baş aşçı incelemesi): Genel Bakış özet ekranı (Dikkat gerektirenler, trafik çıkışı IPv4/IPv6 ve kayıtlı/uygulanan kapsam ayrı, bağlantılar, tanım sayıları); veri kullanımı her bağlantının kendi satırında (son 7 gün, kota çubuğu); olay geçmişi ayrı "Olaylar" sekmesinde. GTK smoke TR/EN geçti, ekran görüntüleri `.superpowers/sdd/2026-11-10-audit-fixes/ui-screens/`.
- Rootless suite (11 Kasım, `0bf1883`): 608 passed, 0 failed; fmt, clippy (iki özellik seti), diff-check temiz. Push yapılmadı; CI çalışmadı (NOT VERIFIED).

### Sonraki adım

Kullanıcı kararı: `UsePrimary` korumasının kurulu sahipli akışlara davranışı (yeni VM onayıyla sayaçlı kanıt, sonra tasarım). Ardından kullanım Plan 2 için `writing-plans`. Push/CI, MSRV 1.89 ve `uuid` sabitlemesi hâlâ kullanıcıda.

## Önceki kayıt — inceleme bulguları düzeltmeleri (10 Kasım 2026)

- 10 Kasım proje incelemesinin 5 hatası (H1–H5) ve 11 eksiği (E1–E11) `docs/superpowers/plans/2026-11-10-audit-fixes.md` (`4e41925`) planına alındı; kullanıcı `/sous-chef:fire` ile yürüttü (Codex biletleri, baş aşçı satır satır inceleme ve yerel doğrulama). Defter: `.superpowers/sdd/2026-11-10-audit-fixes/progress.md`.
- Kapananlar:
  - H1 Snap/Flatpak sembolik bağlantı tespiti — `656ce38`, `tests/application_sandbox_contract.rs`, `ui::desktop_catalog::tests::sandbox_launcher_is_not_selectable_as_a_host_application` (artık geçiyor).
  - H2 gizli pencerede masaüstü bildirimi, kapanan abone hemen düşer — `656ce38`, `ipc_contract::closed_subscriber_is_dropped_without_waiting_for_an_event`, GTK smoke.
  - H3 kayıtlı ama uygulanmamış hatlar, kota penceresinde daemon hatası — `656ce38`, `usage_ipc_contract::{saved_but_unapplied_lanes_are_sampled_and_accept_a_quota, applied_lane_wins_over_a_saved_lane_with_the_same_id}`, `ui::controller::tests::quota_save_reports_the_daemon_error_and_sends_correction_only_after_success`.
  - H4/H5/E4 kullanım sorguları ayrı hata alanı, köprü eşzamanlı teslim, 3 sn zaman aşımı — `b321835`, `ui::session::tests::usage_failures_never_replace_routing_errors_or_block_polling`, `tests::{events_and_polls_flow_while_a_mutation_is_waiting, a_usage_timeout_does_not_reconnect}`.
  - E2 engellenme olayı, E3 adres gizleme — `b321835`, `losing_every_approved_exit_is_recorded_once`, `recorded_messages_never_contain_addresses`.
  - E9 TR yüzde eki, ondalık virgül, hız taşıma, bağlı olmayan kotalı hat — `703ae53`, `turkish_percent_suffix_follows_the_spoken_number`, `same_second_samples_carry_into_the_next_rate`, GTK smoke.
  - E8 değişmeyen depoyu yazmama ve kapanışta flush — `703ae53`, `idle_samples_do_not_dirty_the_store`, `fast_ticks_write_at_most_every_thirty_seconds_and_flush_on_demand`; kalıcı kayıt hatasında 30 sn'lik yeniden deneme (bağımsız incelemenin #5 bulgusu) — `a_failing_save_is_retried_on_the_thirty_second_cadence`.
  - E10 yalnız kullanım yolu için kapandı: durum dizini/boot id çözülemezse daemon kullanım servisi olmadan açılır (`open_usage_without_*`). HOME ve XDG_CONFIG_HOME ikisi de yoksa daemon yapılandırma dosyasını bulamadığı için hâlâ açılmaz; bu bilinçli ve değişmedi.
  - E1 CLAUDE.md, E7 CLI taşıma notu, E11 CI tanımı — `16e3191` (CI push edilmediği için çalışmadı: NOT VERIFIED).
- Yeni bulgu ve düzeltme: 0.1.2 kilit güncellemesi MSRV'yi bozmuştu (`uuid` 1.29.2 → rustc 1.89); `uuid` 1.23.3'e sabitlendi — `8df2141`. MSRV'yi yükseltmek kullanıcı kararı.
- Bağımsız inceleme (taze Opus incelemecisi, `4e41925..7fdf637`): Kritik/Önemli yok; 10 Küçük bulgu. Kalıcı kayıt hatasında saniyede bir yeniden deneme etkisi nedeniyle Önemli'ye yükseltilip düzeltildi; kalanlar defterde ertelendi.
- Doğrulama (10 Kasım, `703ae53`): rootless suite stable'da ve rustc 1.87'de 595 passed, **0 failed**, 2 ignored; fmt, clippy (iki özellik seti), release build, root no-run, GTK smoke temiz.
- Açık kalanlar: E5 (geri almada korumalı geçiş, Görev 9) ve E6 (aralıklı katı RPF testi, Görev 10) yeni onaylı tek kullanımlık VM bekliyor; etkileşimli Polkit, Debian/Fedora/aarch64, CI'ın gerçek çalışması NOT VERIFIED. Ertelenen küçükler defterde (örnekleyici her turda `config.json` okur, kota penceresi daemon'un İngilizce hata metnini gösterir, ayrıntı penceresi açıkken kota eşiği masaüstü bildirimine düşer).
- Push yapılmadı.

### Sonraki adım

VM onayı gelirse Görev 9–10; gelmezse kullanım Plan 2 için `writing-plans`.

## Önceki kayıt — veri kullanımı, kota ve olay geçmişi Plan 1/3 (10 Kasım 2026)

- Onaylı tasarım (`docs/superpowers/specs/2026-11-09-usage-and-events-design.md`) üç plana bölündü. Plan 1 (`docs/superpowers/plans/2026-11-10-usage-quota-events.md`, `c8afed1`) tamamlandı; kullanıcı `/sous-chef:fire` ile yürüttü: görevler Codex'e aşamalı biletlerle verildi, her aşama baş aşçı tarafından satır satır incelendi, testler/GTK smoke yerelde koşuldu, commit'ler baş aşçının. Karar defteri: `.superpowers/sdd/2026-11-10-usage-quota-events/progress.md` (yerel).
  - `7d753c5` Task 1–3: `routelane::usage` takvim, kota ayarı, sysfs sayaç, kullanım deposu (yeniden başlatma/reboot güvenli delta, düzeltme, dönemde bir eşik), 30 gün/5.000 olay deposu.
  - `fa8e059` Task 4–5: daemon IPC protocol 4 (runtime 3 kaldı), GetUsage/SetQuota/CorrectUsage/ListEvents/ClearEvents, örnekleyici (30 sn / ayrıntı açıkken 1 sn), olay kaydı, kota masaüstü bildirimi (UI açıkken toast olayı).
  - `48b9250` Task 6–7: UI oturumu, kota çubuğu ve grafik, Bağlantılar satırları, hat ayrıntısı, kota penceresi.
  - `e510b31` Task 8: Genel Bakış kullanım/son olaylar kartları, olay geçmişi sayfası, kota toast'u.
  - Task 9: README “Data usage, quota and event history”, paket contract'ı, bu kayıt.
- Doğrulama (10 Kasım, `e510b31` + Task 9): rootless suite 570 passed, 1 bilinen Snap hatası, 2 ignored; fmt, clippy (iki özellik seti), release build, root no-run, GTK smoke (TR/EN ekran görüntüleri `.superpowers/sdd/2026-11-10-usage-quota-events/screens/`) temiz.
- NOT VERIFIED: gerçek oturumda masaüstü bildirimi, uzun süreli örnekleme doğruluğu ve operatör sayacıyla karşılaştırma, gerçek Wi-Fi arayüzü notu; kernel değişikliği yok (bu plan kernel'e yazmaz).
- Ertelenen küçükler defterde: hızlı modda her saniye kayıt, TR yüzde eki ('i sabit), HOME yokken daemon açılmaz, bozuk usage-settings.json kenara alınmaz, kota penceresi TR'de nokta ondalık, ifindex değişiminde yeni kartın boot'tan beri sayacı bir kez eklenir.
- Kullanıcının `Cargo.toml`/`Cargo.lock` (0.1.2) değişiklikleri hâlâ commit edilmedi; bu işe karışmadı. Push yapılmadı.

### Sonraki adım

Plan 2 (B: RouteLane'in yönlendirdiği adlı sayaçlar, grant sahibine açık helper sayaç metodu, yükseltme şartı) için `writing-plans`; ardından Plan 3 (canlı bağlantılar, NFLOG, resolved ad eşlemesi). İkisi de helper/nft değiştirir; kernel kanıtı için yeniden onaylı tek kullanımlık VM gerekir.

## Önceki kayıt — seçici yönlendirme Task 9–10 (10 Kasım 2026)

- Kullanıcı açık onayıyla tek kullanımlık VM `routelane-test-u2404-20261109` (Ubuntu 24.04.5, 6.8.0-147) oluşturuldu; root testleri ve paket kurulumu yalnız onun içinde. Diğer Multipass VM'lerine, host ağına ve kurulu pakete dokunulmadı.
- `e9bb59b` Task 9: `tests/root/selective_routing.rs` + harness'e hat olmayan lab köprüsü (`10.65.201.0/24`, `fd00:65::/64`); 5 gerçek trafik senaryosu PASS, `UsePrimary` taban RED 5/5 gerçek assertion'da; tam root suite 25/25 standart ve strict RPF (bir strict koşuda mevcut bir senaryoda tek prob fazlası → aralıklı, çözülmedi). Kanıt: `docs/selective-routing-verification.md`.
- Task 10: README seçici kapsam, önizleme/onay, CLI `--acknowledge-routing-impact` (çıkış 6), protocol 3, schema-2 cleanup→yeniden yetkilendirme ile güncellendi (taslağı sous-chef:fire/Codex yazdı, satır satır incelendi); paket contract'ı README/sürüm sabitlerini sabitler. `system_bus_acceptance.sh` protocol 3 + açık `UsePrimary` ile VM'de kurulu `.deb` (sha256 `5809d7ef…`) üzerinde PASS (test Polkit kuralı).
- Doğrulama (10 Kasım): rootless suite 529 passed, 1 bilinen Snap hatası, 2 ignored; fmt, clippy (iki özellik seti), `git diff --check`, release build, GTK smoke, root no-run temiz.
- NOT VERIFIED: etkileşimli Polkit ajanı, silahlıyken paket yükseltmesi, gerçek bus'ta sürüm karışımı, V1/V3 kesinti gerçek kernel'de, seçici modda uygulama cgroup'u, gerçek D-Bus topology yakalaması, Debian/Fedora/aarch64, CI.
- Host paket güncellemesi, canlı RouteLane'in yeniden etkinleştirilmesi, mevcut lab kuralının düzenlenmesi ayrı kullanıcı kararıdır; bu plan yürütmesinden çıkarılmaz. Push yapılmadı.

### Sonraki adım

Son bütün-dal incelemesi (öz-inceleme; istenirse sous-chef:taste ile çapraz model), ardından onaylı kullanım/olay tasarımının (`docs/superpowers/specs/2026-11-09-usage-and-events-design.md`) uygulama planı (`writing-plans`).

## Önceki kayıt — seçici yönlendirme Task 3–8 tamamlandı (9 Kasım 2026)

- Plan `docs/superpowers/plans/2026-10-22-selective-routing.md` main üzerinde inline (alt ajan/worktree yok) yürütülüyor; ayrıntılı karar defteri `.superpowers/sdd/2026-10-22-selective-routing/progress.md` (yerel). Task 1–8 tamam, ledger'da `Task N: complete` satırları var:
  - `7a7c636` Task 3: journal V3, cleanup-only V2; boş V2 journal canlı kaynakları sahiplenmez.
  - `0b5164a` Task 4: `KernelPlan.unmatched_traffic`; PreserveSystem'de eşleşmeyen trafik işaretsiz/NAT'sız OS'ye kalır, foreign mark yalnız açık Route/Direct kapsamında reddedilir.
  - `9284a96` Task 5: seçici guard yalnız active∪pending açık kural kapsamı + sahip akışlar; aktivasyon fazında guard değiştirilen neslin kapsamını da tutar (`render_activated_nft_document`, journal V3 activated fingerprint aynı renderer).
  - `dceda46` Task 6: IPC/runtime protocol 3, helper `GetRuntimeProtocol` ön kontrolü (kayıt/cleanup/orphan öncesi), `RuntimeStatus.unmatched_traffic` helper kaydından; daemon plan moduyla eşleştirir.
  - `560c843` Task 7: salt okunur `PreviewProfile`/`routing_preview` (bağlı ağ çakışması, Any/Any uyarısı); helper bus sınırında taze topology; CLI `--acknowledge-routing-impact`, onaysız çıkış kodu 6, önizleme yoksa her zaman ret.
  - `c8da514` Task 8: GTK `routing-scope` seçici, önizleme→etki onayı (draft+epoch bağlı, tek kullanımlık), Genel Bakış kayıtlı/uygulanan kapsam ayrı, Direct = “Ana hattı kullan”. TR/EN ekran görüntüleri `.superpowers/sdd/2026-10-22-selective-routing/screens/`.
- Doğrulama (9 Kasım, `c8da514`): `cargo test --all-targets --no-fail-fast` → 528 passed, 1 failed (önceden bilinen `ui::desktop_catalog::tests::sandbox_launcher_is_not_selectable_as_a_host_application`, Snap symlink), 2 ignored; fmt ve clippy (default + root-integration) temiz; izole GTK smoke (`scripts/run-gtk-smoke.sh`) 1 passed. Suite tam yeşil değil.
- NOT VERIFIED: gerçek kernel/nft trafiği, helper'ın gerçek topology yakalaması (`inspect_with_observed_networks`), gerçek system-bus/Polkit, Debian/Fedora/aarch64. Onaylı tek kullanımlık VM yok (`multipass list`: yalnız kullanıcının central/master/slave/pits VM'leri; dokunulmadı).
- Push yapılmadı; main origin'in önünde. Host kurulum/servis/profil/canlı ağ değişmedi.

### Sonraki adım

Task 9 (gerçek kernel/lab/yükseltme kabulü) yeni bir `routelane-test-*` tek kullanımlık VM gerektirir; **kullanıcının açık onayı olmadan VM oluşturma**. Onay gelirse `tests/root/selective_routing.rs` + `docs/selective-routing-verification.md`; gelmezse compile-only + NOT VERIFIED kaydı. Ardından Task 10 (README, paket contract, `.deb` içerik kontrolü, handoff) ve son bütün-dal incelemesi. Sonra onaylı kullanım/olay tasarımının (`docs/superpowers/specs/2026-11-09-usage-and-events-design.md`) uygulama planı.

## Önceki kayıt — seçici yönlendirme uygulama planı (22 Ekim 2026)

- Kullanıcı son “Devam et” ile yazılı seçici yönlendirme tasarımını onayladı. `writing-plans` kullanılarak `docs/superpowers/plans/2026-10-22-selective-routing.md` yazıldı; tasarımın durum satırı onaylandı olarak güncellendi. Yalnız bu iki belge `d09124d` (`docs(routing): plan selective routing implementation`) commit'ine alındı. Önceki tasarım commit'i `8e96baf` korunuyor.
- **Plan kullanıcı incelemesini bekliyor; Task 1 dahil hiçbir uygulama görevi başlamadı.** Kullanıcının bir sonraki onayı planı kapsıyorsa Task 1'den başlanabilir; yeniden tasarım/plan döngüsü başlatma. Korunan yürütme seçimi main/inline, alt ajan ve yeni worktree yoktur.
- 10 görev: frozen V2 journal/V3 profil kanıtı → zorunlu mod/ConfigV4 → cleanup-only yükseltme → seçici nft/planner → scoped transaction guard → protocol3/grant/applied mode → root-observed lab önizlemesi/CLI onayı → GTK → gerçek kernel/VM kabulü → tam regresyon/paket/devir. Task 9'un trafik kanıtı olmadan düzeldi veya kurulum hazır deme.
- Plan öz incelemesi: spec §1–10 görevlerle eşleştirildi, beş Review Focus durumu ilgili testlere bağlandı; kesin tip/API adları, literal davranış assertion'ları ve RED/GREEN komutları yazıldı. `git diff --check` ve staged dokümantasyon kontrolü geçti. Bu tur yalnız dokümantasyon: uygulama testleri/derleme/VM testi çalıştırılmadı.
- Önceden kirli kaynak/Cargo/README/CIDR/nesil değişiklikleri korundu ve commit edilmedi. `docs/handoff.md` önceki kullanıcı tercihiyle kalıcı kayıt olarak güncellendi, bu commit'e alınmadı; AGENTS.md değişmedi. Host servis/paket/profil/kernel/lab VM'lerine dokunulmadı; canlı lab erişimi hâlâ doğrulanmış değil.

### Sonraki adım ve Suggested Skills

`rtk git status --short --branch` ve `rtk proxy sed -n '1,280p' docs/superpowers/plans/2026-10-22-selective-routing.md` ile başla. Plan onayından sonra `executing-plans`, `test-driven-development` ve gerektiğinde `implement`; önce tam başlangıç test koşusu ve dirty baseline ayrımı, sonra frozen kanıt/Task 1. Sonuçlar için `verification-before-completion`, kalıcı kayıt için `handoff`. Plan yürütme onayı canlı RouteLane'i kapatma/yeniden açma, host kurulumu veya mevcut lab kuralını düzenleme izni değildir.

## Önceki kayıt — seçici yönlendirme tasarımı (22 Ekim 2026)

- Kullanıcı eşleşmeyen trafiğin OS davranışını korumasını istedi ve açıklanan hedefe “devam et” dedi. Bu, 14 Ekim'deki tüm eşleşmeyen internet trafiğini ana hatta taşıma varsayılanını değiştirir; önceki özellik ayrı opt-in olarak korunacak.
- Mimari tasarım becerisi kullanıldı. Yazılı tasarım: `docs/superpowers/specs/2026-10-22-selective-routing-design.md`; yalnız bu belge commit edildi: `8e96baf` (`docs(routing): define selective routing and system preservation`). **Yazılı tasarım kullanıcı incelemesini bekliyor; uygulama planı ve ürün uygulaması henüz yok.** Genel “devam et” onayını henüz var olmayan planın onayı sayma.
- Tasarım: `PreserveSystem` varsayılan, `UsePrimary` açık onaylı seçenek; mode planner/hash/runtime grant'e dahil. Global foreign-mark reject ve seçici transaction guard kapsamı daralır; açık Block/Route önceliği, owned-flow NAT/affinity ve dar yetki korunur. Config/desired schema 4, IPC/runtime 3, journal 3 öneriliyor; eski V2 plan/hash dondurulmuş decoder ile yalnız exact cleanup, modern activation öncesi temizlik ve yeniden yetkilendirme.
- `Direct` ana hattır; gerçek OS-bypass diye sunulmayacak. Etkin `10.65.201.0/24 → Ethernet` varsa bu açık bir eşleşmedir: sessiz silme/bypass değil, çakışma önizlemesi ve kullanıcının düzenleme/devre dışı bırakma/açık onayı gerekir. Eski mark/NAT uygulanmış socket'lerin kesintisiz taşınacağı iddia edilmez; yeni bağlantı ile doğrulama şart.
- Bu turda yalnız dokümantasyon yazıldı; uygulama testleri yeniden çalıştırılmadı. `git diff --check` ve yeni belgenin staged diff kontrolü geçti; kaynak incelemesi global output fallback, foreign reject, global guard ve exact rollback riskini doğruladı. Önceki 451 passed/1 failed/2 ignored ve diğer doğrulamalar tarihsel, bu tasarımın uygulandığına kanıt değil.
- Önceki CIDR/nesil düzeltmeleri ile başlangıçta kirli bulunan `Cargo.toml`/`Cargo.lock` korundu; bu commit'e alınmadı. AGENTS.md değiştirilmedi, alt ajan/worktree yok. Profil, kurulu paket, servis, VM ve canlı kernel ağına dokunulmadı; kullanıcının lab erişimi düzeltilmiş sayılmıyor.

### Sonraki adım ve Suggested Skills

Önce `rtk proxy sed -n '1,180p' docs/superpowers/specs/2026-10-22-selective-routing-design.md` ve `rtk git status --short --branch`. Yazılı tasarım için kullanıcı yanıtını al; onaydan sonra `writing-plans` ile ayrı uygulama planını yaz ve yürütme öncesi plan onayını tamamla. Ardından `test-driven-development` / `implement`, en sonda `verification-before-completion`; devir kaydı `handoff` ile yine bu dosyaya. Canlı lab için RouteLane'i devre dışı bırakma/manuel RPDB istisnası ayrıca konuşuldu fakat kullanıcı bu host mutasyonu seçeneklerinden birini onaylamadı.

## Önceki kayıt — kapatma sonrası nesil uyuşmazlığı (22 Ekim 2026)

- Kullanıcı `ActivateRuntime: runtime activation expected generation 2 but 0 is applied` hatasını bildirdi ve dar düzeltmeyi onayladı. Salt okunur gözlemde daemon generation=2/applied_profile=null, helper plan=null/runtime generation=0/Inactive ve RouteLane nft tablosu yoktu.
- Neden: `DaemonService::deactivate` başarılı cleanup sonrasında planı siliyor ama `state.generation` değerini koruyordu. Artık yalnız cleanup başarılı olduktan sonra nesil 0 olur; başarısız cleanup uygulanmış nesli ve planı korur. Helper'ın generation/CAS, Polkit ve sahiplik kontrolleri değiştirilmedi; otomatik hata tekrar denemesi eklenmedi.
- `src/ui/session.rs`: aynı bağlantı epoch'unda önce daemon'un monoton `event_sequence` değeriyle sırala; daha yeni sıra numarası cleanup sonrası daha düşük helper neslini taşıyabilir. Düşük sıra numaralı eski güncellemeler ve aynı sıra numarasındaki düşük nesiller reddedilir. Böylece başarılı yeniden aktivasyon arayüzü beklemede bırakmaz.
- Regresyonlar: `tests/primary_daemon_contract.rs` nesil 2 → cleanup → 0 → activate → 1 döngüsünü iki kez doğrular; gecikmiş eski helper bildirimi kapatılan runtime'ı canlandıramaz. UI testi nesil sıfırlanmasını/yeni aktivasyonu kabul eder ve eski yüksek nesilli olayı reddeder. `tests/ipc_contract.rs` başarısız cleanup'ta neslin korunmasını, başarılı cleanup'ta sıfırlanmasını doğrular.
- RED gözlendi: yeni daemon testleri `stale expected generation` ve 2≠0; yeni UI testi 8≠0 hatası verdi. Düzeltmeden sonra IPC + primary daemon **47/47 PASS**, UI session **18/18 PASS**.
- Güncel tam tur: `rtk cargo test --all-targets --no-fail-fast` **451 passed, 1 failed, 2 ignored**, exit 101. Tek hata bu turdan önce yeniden üretilen `ui::desktop_catalog::tests::sandbox_launcher_is_not_selectable_as_a_host_application`; bağımsız Snap/symlink sorunu çözülmedi. Tam suite GREEN değil.
- `rtk cargo clippy --all-targets -- -D warnings`, `rtk proxy cargo fmt --all -- --check`, `rtk git diff --check`, `rtk cargo build --release --bins`: PASS. `rtk proxy bash scripts/run-gtk-smoke.sh`: izole GTK oturumunda **1/1 PASS**. Gerçek kernel/Polkit/VM testi bu turda çalıştırılmadı.
- Kurulu binary/paket/servisler, kullanıcı yapılandırması ve canlı host ağı değiştirilmedi. Önceki CIDR/mükerrer değişiklikler korundu; yeni düzeltme de commit edilmedi. Yeni worktree/alt ajan kullanılmadı; inceleme aynı ajan tarafından yapıldı.

### Kalan iş ve sonraki adım

Multipass yerel köprü trafiğini lane yönlendirmesinden koruma işi daha önce onaylandı fakat **henüz uygulanmadı**. Önceki inceleme: `10.65.201.0/24` için açık lane kuralı yerel `mpqemubr0` rotasının önüne geçiyor; grant-filtered topology köprünün connected prefix'ini plandan çıkarıyor. Direct, OS-yerel bypass değildir. Çözüm açık Block kurallarını, dar exit grant'ini ve eski journal'ın exact rollback/cleanup uyumunu korumalı; yalnız RFC1918 geneli için koşulsuz bypass ekleme. Mevcut kullanıcı lab VM'lerini test ortamı sanma ve canlı ağı yeniden etkinleştirme.

Önce `rtk git diff -- src/daemon/service.rs src/ui/session.rs tests/primary_daemon_contract.rs tests/ipc_contract.rs` ile bu düzeltmeyi ayır; hızlı doğrulama `rtk cargo test --test primary_daemon_contract --test ipc_contract`. Paket kurulumu veya canlı servis/ağ işlemini ayrıca kapsamla eşleştir; kaynak düzeltmesi kurulu sürümün güncellendiği anlamına gelmez.

### Suggested Skills

Yerel köprü sorunu için `systematic-debugging`, `test-driven-development`; tamamlanma kanıtı için `verification-before-completion`; sonraki kalıcı devir kaydı için `handoff`. Kullanıcının repo içindeki kalıcı kayıt tercihi `/tmp` varsayımından üstündür.

## Önceki kayıt — CIDR ve mükerrer kurallar (22 Ekim 2026)

- Kullanıcı `10.65.201.0/24` girişi ve uygulama/kernel tarafında mükerrer kayıtların engellenmesini istedi; kaynak + normalize hedef + eylem/lane tanımını onayladı. Ticari analiz talebinin yerine bu uygulama işi geçti.
- Başlangıç: temiz `main`, HEAD `ae518c8` (`add handoff.md`), origin ile aynı. Bu turdaki değişiklikler commit edilmedi; alt ajan/worktree kullanılmadı. AGENTS.md değiştirilmedi. Bu dosya artık Git takibinde; aşağıdaki eski ignore uyarısı tarihsel.
- CIDR zaten destekleniyordu; artık editor ve planner host bitlerini sıfırlıyor (`10.65.201.25/24` → `10.65.201.0/24`). IP ile `/32` veya `/128` karşılığı, domain case/son nokta farkı mükerrerlik kontrolünde eşdeğer. ID/öncelik/aktiflik farkı yeni kural sayılmaz. Farklı kaynak, eylem/lane veya yalnız örtüşen farklı ağlar korunuyor; düzenleme kendisini dışlıyor.
- `src/domain/{rule,profile}.rs`: tipli eşdeğerlik anahtarı ve ortak profil doğrulaması. Uygulama seçiminde executable/include_children esas; launcher/desktop alias metadata'sı aynı süreç kuralını ikinci kez tanımlayamaz. `src/ui/rule_editor.rs` ve `i18n.rs`: kaydetmeden önce TR/EN uyarı. Config ve CLI aynı domain doğrulamasını kullanıyor.
- `src/backend/{plan,planner}.rs`: DNS alias'ları aynı aile/hedef/eyleme derlenirse ilk eşleşmeyi koruyarak tek verdict üret; kayıtlı mantıksal kuralları silme. `privileged.rs`: yalnız yeni ApplyPlan/backend.apply girişlerinde mükerrer derlenmiş planı kernel komutundan önce reddet. Eski journal decoder'ına daha katı kontrol eklenmedi; eski mükerrer içeren committed journal'ın exact cleanup regresyonu geçti.
- Eski JSON'daki mantıksal mükerrerler yükleme/import sırasında reddedilir, dosya sessizce düzeltilmez/silinmez; hata verilen kayıtlar kullanıcı tarafından düzenlenmeli. Yabancı nftables/iptables/routing kaynaklarına dokunulmadı; yeni iptables backend'i eklenmedi.

### Bu turdaki doğrulama

- RED: yeni domain testlerinde iki, editor testlerinde üç, planner testlerinde iki, privileged duplicate-plan testlerinde iki davranış hatası görüldü; ardından uygulama yapıldı. Yeni tek başına eski-journal cleanup fixture'ında fazladan metainfo placeholder hatası düzeltildi; üretim sahiplik kontrolü gevşetilmedi.
- `rtk cargo test --all-targets --no-fail-fast`: **448 passed, 1 failed, 2 ignored**, exit 101. Tek hata başlangıçta da bağımsız yeniden üretilen `ui::desktop_catalog::tests::sandbox_launcher_is_not_selectable_as_a_host_application`; `/usr/bin/snap` bu makinede `../lib/snapd/snapd` symlink'i olduğundan mevcut basename kontrolü `sandbox` döndürmüyor. Bu ayrı hata kapsam dışı bırakıldı; tam suite GREEN değil.
- `rtk cargo test --test duplicate_rule_contract`: **4/4 PASS**. Config no-write/import, CLI daemon'a hiç bağlanmama, planner/nft verdict tekilleştirme ve tekrarlanan apply'da NFT/route/rule büyümemesi regresyonları tam turda geçti.
- `rtk proxy bash scripts/run-gtk-smoke.sh`: **1/1 PASS**; gerçek diyalog mükerrerde açık kalıyor/uyarı veriyor/save çağırmıyor; hedef düzeltilince canonical CIDR kaydediliyor. Özel Broadway/session bus; kullanıcının masaüstü/config'i kullanılmadı.
- `rtk cargo clippy --all-targets -- -D warnings`, `rtk proxy cargo fmt --all -- --check`, `rtk git diff --check`: PASS.
- `rtk cargo test --test root --features root-integration --no-run`: derlendi. Gerçek kernel/VM testleri bu turda **çalıştırılmadı**; host ağ/servis/paket kurulumu değiştirilmedi. Önceki dağıtım yayın kapıları hâlâ ayrı kanıt gerektirir.

### Devam noktası

Önce `rtk git status --short --branch` ve bu turdaki diff'i oku. Ayrı Snap tespiti sorununa geçilecekse başlangıç komutu:

```bash
rtk cargo test --bin routelane ui::desktop_catalog::tests::sandbox_launcher_is_not_selectable_as_a_host_application -- --exact
```

Bu yeni davranışın kernel kabulü gerekirse yalnız yetkilendirilmiş disposable VM'de çalıştır; canlı host üzerinde genel kural temizliği yapma. Geçmiş failover doğrulaması için `docs/primary-failover-verification.md` geçerli kaynak olmaya devam ediyor.

## Önceki kayıt — hafıza güncellemesi (15 Ekim 2026)

- Kullanıcının son isteği son yapılanların hatırlanmasıdır; bu turda yalnız bu belge güncellendi. Yeni kod, paket kurulumu, VM işlemi veya canlı ağ değişikliği yapılmadı.
- Başlangıç HEAD'i `6d0bf080a50c9823a335557127835d0c8b489d35` (`add AGENTS, CLAUDE`). `rtk git status --short --branch` çıktısında `main...origin/main` ve temiz çalışma ağacı görüldü. Aşağıdaki oturum 3'teki kirli baseline bilgisi artık güncel değildir: kalan değişiklikler bu commit'e alınmış.
- 12 görevin uygulanmış olması bütün yayın kapılarının geçtiği anlamına gelmez. Güncel kabul kaynağı `docs/primary-failover-verification.md` dosyasıdır. Ubuntu 22.04/24.04 kayıtlarında iki root modunda temiz 18/18 var; Ubuntu 26.04'te sayaç/verim eşiği kaynaklı aralıklı başarısızlıklar var, bu satır temiz PASS değil.
- Son runtime düzeltmesi `6a0994f` yalnız rootless testlerle doğrulanmış. Eski VM sonuçları veya 433 testlik tarihsel kayıt, güncel HEAD'in yeniden doğrulandığı şeklinde sunulmamalı. Bu hafıza güncellemesinde testler yeniden çalıştırılmadı.
- Debian 12/13, Fedora 43/44 gerçek kurulum/kernel/Polkit, tüm aarch64 satırları, etkileşimli Polkit ajanı, dağıtımlarda GTK açılışı, firewalld/SELinux ve CI matrisi hâlâ NOT VERIFIED. Fedora container'ında RPM üretmek bunların yerine geçmez.
- Devralan kişi önce bu bölümü ve doğrulama kaydını okumalı. Eski Task 6'dan tekrar başlamamalı; §1–9 tarihsel oturum 1 notlarıdır. Sıradaki teknik iş, yeni kullanıcı talebi doğrultusunda Ubuntu 26.04 aralıklı testlerini teşhis etmek veya eksik dağıtım/architecture kabul altyapısını hazırlamaktır; yeni VM/host yetkilerini önce kapsamla eşleştir.
- Devir kaydını güncellerken her komutu yığmak yerine önemli kararları, commit'i, gerçekten çalıştırılmış doğrulamaları, açık riskleri ve bir sonraki dar adımı kaydet. AGENTS.md bu turda değiştirilmedi.
- Saklama sınırı: `.gitignore` içindeki `docs/*` kuralı bu dosyayı yok sayıyor; `git ls-files -- docs/handoff.md` boş. Kayıt bu çalışma dizininde kalıcıdır fakat yeni klona otomatik gelmez. Bu turda ignore kuralı değiştirilmedi, dosya stage/commit edilmedi.

Güncel duruma dönmek için depo kökünde ilk komutlar:

```bash
rtk git status --short --branch
rtk git log -8 --oneline
rtk proxy sed -n '1,240p' docs/primary-failover-verification.md
```

Bu bölümün altındaki eski oturum durumları, bu güncel kayıtla çeliştiklerinde tarihsel bağlam olarak değerlendirilmelidir.

## 0. Güncel durum (oturum 3, 15 Ekim 2026 — önce bunu oku)

- **Planın 12 görevi uygulandı** (main, inline). Task 6–10 commit'leri: `0ea197b`, `d602642`, `8b8c6bd`, `490ad13`, `68e17f5`, `725e48e`, `500df8b`, `3007a1c`.
- **Task 11:** `547ced5` (carrier kaybında `linkdown` route'larla failover), `be6faa4` (kernel kabulü + gerçek system-bus/Polkit betiği `tests/root/system_bus_acceptance.sh`, `docs/primary-failover-verification.md`).
- **Task 12:** `65dd39f` (kullanıcının paketleme güvenilirlik hunk'ları, kullanıcı onayıyla ayrı commit), `3ed607e` (nft 1.0.2/1.1.6 dump uyumu), `9546a18` (rpm, paket sözleşmesi, `polkitd | policykit-1`, Ubuntu matrisi).
- **Son inceleme (self-review, alt ajan yok):** `d1583de` başarısız geçişin kendi rollback bildirimleriyle sonsuz tekrarını ve tutulan journal’ın sürekli replay’ini üstel beklemeyle durdurdu; `6a0994f` tekrar başarısız kurtarmanın Degraded durumunu ve sonraki deneme zamanlayıcısını kaybetmemesini sağladı. 26.04’te sayaç tabanlı iki testte aralıklı hata var (doğrulama belgesi).
- **Kanıt:** Ubuntu 22.04/24.04/26.04 (x86_64) root süiti iki modda 18/18, system bus + silahlı yükseltme, reboot ve kaldırma PASS. Fedora rpm yalnız container'da üretildi.
- **Yayın kapısı AÇIK DEĞİL:** Debian 12/13, Fedora 43/44, aarch64, etkileşimli Polkit ajanı, GTK'nın dağıtımlarda başlatılması, firewalld/SELinux, CI matrisi NOT VERIFIED.
- **VM'ler:** onaylı test VM'i `routelane-test-u2404-20261014` duruyor; `routelane-test-u2204-20261015` ve `routelane-test-u2604-20261015` bu oturumda kullanıcı onayıyla açıldı ve iş bitince silindi.
- **Kirli ağaç:** kullanıcının kalan hunk'ları unstaged (`.gitignore`, `README.md` (+ schema v3 düzenlemesi), `src/application/process.rs`, `src/backend/inspect.rs`, `src/backend/privileged.rs` baseline hunk'ları, `src/daemon/service.rs`, `tests/ipc_contract.rs`, `docs/reliability-audit.md`). VM koşuları bu hunk'lar dahil çalışma ağacından yapıldı.
- **Sıradaki dar adım:** Debian/Fedora/aarch64 için hipervizör/imaj; kalan kullanıcı hunk'larının kendi commit'i; ertelenen küçükler `progress.md` içinde `Final: minor (deferred)`.
- Aşağıdaki §1–9 oturum 1 sonundaki durumu anlatır; "yarım/bekliyor" ifadeleri artık geçerli değildir.

## 1. Önce bunu bil

**Ana bağlantı/failover özelliği henüz tamamlanmadı.** Onaylı 12 görevden 1–5 commit edildi; 6. görev çalışma ağacında devam ediyor; 7–12 bekliyor. Ara derlemeleri tamamlanmış ürün gibi kurma, yayınlama veya kullanıcının canlı ağına uygulama.

Son kullanıcı talebi geliştirmeyi sürdürmek değil, `AGENTS.md` ve bu devir belgesini oluşturmaktır. Bu turda kaynak koduna dokunulmadı. Devam etmeden önce güncel kullanıcı talebini doğrula.

Çalışma dizini: RouteLane deposunun kökü. Dal: `main`; bu belgenin hazırlanmasında `origin/main` karşısında 11 commit ilerideydi. HEAD:

```text
9fe6e0162eab89feb865938b9e2babdde48dc517
```

Kullanıcı önceki uygulamada **main üzerinde, inline; yeni worktree ve alt ajan olmadan** ilerlemeyi seçti. Bağımsız inceleme yapılmış gibi raporlama. Multipass'ta ayrı test VM'i kullanımı onaylı; host kurulumu/canlı ağ mutasyonu için bu onayı genelleme.

## 2. Nereden okunmalı?

Depo köküne geçtikten sonra sırayla:

1. `AGENTS.md`: kısa katkı, komut ve güvenlik kuralları.
2. `docs/superpowers/specs/2026-10-14-primary-connection-failover-design.md`: onaylı gereksinimler ve güvenlik sınırı.
3. `docs/superpowers/plans/2026-10-14-primary-connection-failover.md`: görevler, kabul testleri ve bağımlılıklar. Sıradaki başlık **Task 6**.
4. `.superpowers/sdd/2026-10-14-primary-connection-failover/progress.md`: en ayrıntılı yerel karar/test günlüğü. **Git tarafından yok sayılıyor; yeni klonda gelmeyebilir.**
5. `docs/research/primary-failover-kernel.md`: kernel/nft ABI araştırması ve kanıtlar.
6. `README.md`, `docs/reliability-audit.md`, `docs/ui-ux-verification.md`: ürün/mimari ve önceki doğrulamalar. Tarihsel sonuçlar güncel kabul kanıtı değildir.
7. `docs/commercial-roadmap.md`: ticari/açık kaynak kapsamı; teknik görevlere alternatif spesifikasyon değildir.

Yerel çalışma alanındaki `baseline.patch`, `task-*-brief.md`, `task-*-tests.log`, `task*-feature.patch` dosyaları geçmişi yeniden kurmaya yardımcıdır. Bunlar da klona taşınmayabilir. Plan kutucukları tek başına güncel durum kaynağı değildir; commit, diff ve test günlüğüyle karşılaştır.

## 3. Ürün amacı ve sabit kararlar

- Başlangıçta işletim sisteminin varsayılan bağlantısını ana hat kabul et; kullanıcı başka ana hat seçerse önce uyarı/onay al.
- Örnek: Ethernet ana, VINN yardımcı; kurallı siteler/uygulamalar VINN'den, diğer yeni internet bağlantıları ana hattan çıksın.
- Ana hat kesilince yalnızca kullanıcı tarafından onaylanmış yedeklere geç. Ana hat geri geldiğinde 5 saniyelik kararlılık süresini uygula; mevcut sahiplenilmiş yedek bağlantıları zorla koparma, yeni akışları ana hatta yönelt.
- IPv4/IPv6 kararları ayrı. Uygun çıkış yoksa fail-closed; OS default'una sessiz kaçış olmasın.
- Route/Direct/Block ve uygulama bağlılığını koru. V3 migrasyonu salt okunur yüklemede ağı etkinleştirmesin; ilk aktivasyonda semantik değişikliği açıkla.
- OS ana routing tablosunu, DNS'i, yabancı firewall/policy kurallarını ve global sysctl değerlerini yeniden yazma. Global NAT, conntrack flush, IPv6 kapatma veya proxy ile testleri geçiştirme yok.
- Onay, bilinmeyen kaynağın silinmesine izin vermez. Root helper sadece doğrulanmış sahiplik ve dar, tipli sözleşmelerle mutasyon yapar. `Inspect` salt okunur kalır.
- İlk resmi sürümden Ubuntu, Debian, Fedora destek kapsamında; tek Ubuntu testi veya `.deb` üretimi bu taahhüdü doğrulamaz.

Domain kuralları şu anda uygulama anındaki sistem resolver IP snapshot'una dayanır; sürekli DNS/TTL/CDN keşfi yok. DoH/farklı DNS cevapları kaçırılabilir. Desteklenen host uygulamasının süreç ağacını aynı lane'e bağlamak yeni üçüncü taraf bağlantılarını kapsar; aynı browser sürecinin başka sekmelerini de etkileyebilir. Snap/Flatpak bağlılığı ve mevcut socket'leri sonradan taşıma garantisi yok. Bağlantı Sağlığı yerel plana uygunluğu gösterir, sitenin açıldığını kanıtlamaz.

## 4. Tamamlanan commit'ler

| Commit | Teslim edilen parça |
| --- | --- |
| `00e071f` | Ana bağlantı/failover tasarımı |
| `54102dd` | 12 adımlı uygulama planı |
| `57471c3` | Task 1: ConfigV3, routing policy, eski kayıt migrasyonu |
| `254d69a` | Task 2: gözlenen topology, sistem default'u/owned route ayrımı |
| `a2415b6` | Task 3: deterministik aile bazlı failover/failback seçici |
| `af1bf23` | Task 4: explicit primary/source/identity planner modeli |
| `59f3886` | Kernel-canonical nft reject ifadeleri; exact ownership düzeltmesi |
| `9fe6e01` | Task 5: ortak nft JSON/text semantiği, akış bağlılığı, dar kaynak düzeltmesi |

Task 5 öncesi kernel kanıtı: A lane'i doğru mark alırken ARP isteği B'nin `10.10.2.2` kaynağıyla çıkıyordu; cevap yoktu. Düzeltilmiş disposable VM testinde A kaynağı `10.10.1.2` oldu ve cevap alındı. Mark-only route relookup kaynak adresi tek başına düzeltmiyor.

Ortak nft belgesi yerel akış/yerel orijinal kaynak kanıtı, conntrack bağlılığı, kontrol/LAN istisnaları ve scoped egress koruması içerir. `rules_v2_<hash>` zinciri tutarlılık mührüdür; kriptografik yetki imzası değildir. Mühür geçici guard'ı dışlar; pending/guarded journal fingerprint'leri guard'ın tamamını doğrular. Journal kaybolmuşken guard bulunan modern tabloyu otomatik temizlemek şu an güvenli kabul edilmiyor.

## 5. Çalışma ağacı: kullanıcı değişikliklerini koru

Bu belge öncesi index boştu; **hiçbir dosya staged değildi**. Aşağıdaki eski değişiklikler bu failover çalışmasından önce vardı; kullanıcıya ait kabul et:

```text
.gitignore
README.md
data/routelane-helper.service
packaging/deb/build-deb.sh
src/application/process.rs
src/backend/inspect.rs
src/backend/privileged.rs
src/daemon/service.rs
tests/ipc_contract.rs
```

Önceden untracked: `data/routelane-tmpfiles.conf`, `docs/reliability-audit.md`, `packaging/deb/postinst`.

**`src/backend/privileged.rs` hem eski değişiklik hem yeni Task 6 hunks içerir.** Dosyayı topluca commit etme, baseline'a restore etme veya başka dosyadan kopyalama. `baseline.patch` ve Git diff ile hunk bazında ayır. `git add .`, hard reset/clean, tüm dosyayı checkout etme yok.

Yeni Task 6 değişiklikleri:

- `src/backend/interface_settings.rs` (untracked): `InterfaceSettingReceipt`, `MarkAwareRpf`, fixed-purpose backend/system adapter. Yalnız strict effective RPF gerekiyorsa arayüz `src_valid_mark=1`; intent journal callback'i başarılı olmadan yazma yok. Aynı tam cihaz kimliği ve beklenen değerle compare-and-restore; all/default/diğer tunable yazımı yok. **Üretim transaction/journal akışına henüz bağlı değil.**
- `tests/primary_transaction_contract.rs` (untracked): 6 fake-backend scope/lifecycle testi. Bunlar gerçek sysctl yazımı kanıtı değil.
- `src/backend/{nft_document,topology,privileged}.rs`, `tests/nftables_contract.rs`, `tests/fixtures/nftables/three-lane.nft`: değişmez sayısal iif/oif indeksleri, canlı nft dump çözümlemesi. Sembolik çıktıyı eski ad→index ile değil, bounded gerçek Links snapshot'ının kararlı önce/sonra tam kimlik haritasıyla çöz. Sadece indeks tipli operandlar; sayısal-only interface adları belirsiz olduğu için reddediliyor.
- `src/backend/mod.rs`: yeni modül export'u.
- `tests/root/namespace_routing.rs`: `ROUTELANE_TEST_STRICT_RPF=1` sadece testin sahip olduğu client namespace'i strict yapar.
- `src/backend/privileged.rs`: `FakeAppliedStateStore.fail_commit_generation` ve `pending_commit_failure_restores_exact_previous_state`; committed journal save hatasında önceki journal/NFT/plan geri geliyor mu kontrolü.
- `docs/research/primary-failover-kernel.md` ve ignored ilerleme günlüğü: yeni ABI kanıtları/kararlar.

Bu dokümantasyon turunda ayrıca yeni `AGENTS.md` oluşturuldu. Handoff `/tmp` altındadır, Git diff'e girmez.

## 6. Doğrulama: geçmiş ile bugün ayrımı

| Kanıt | Sonuç ve sınırı |
| --- | --- |
| Task 5 son rootless turu | 360 passed, 2 açıkça ignored; fmt/clippy temizdi |
| Task 6 son önceki full rootless turu | Oturum kaydına göre 370 passed, 2 ignored; son rollback testi eklenmeden önce. Bu belge turunda full suite tekrar çalıştırılmadı |
| **Bu tur:** `rtk cargo test --lib pending_commit_failure_restores_exact_previous_state` | **1 passed**, 143 filtered out, exit 0 |
| **Bu tur:** `rtk proxy cargo fmt --all -- --check` | **FAIL**, exit 1; `privileged.rs` yeni fake-store/test bloğu biçimlendirilmemiş. Kod değiştirilmedi |
| Task 5 gerçek helper namespace suite | Ayrı Ubuntu VM'de 6/6 passed; TCP/UDP/IPv6/failback kapsamının tamamı değil |
| Task 6 strict-RPF ek fixture | **5 passed / 1 failed**; A-lane ilk yanıtta %100 kayıp. Journal/settings bağlantısı yapılmadan GREEN değil |
| Gerçek nft 1.0.9 JSON/text gate | Her iki biçimde EXACT 86 obje; eski ifindex2 silinip aynı ad ifindex9 olunca eski literal indeks değişmiyor |
| `root-integration --no-run` | Derleme geçmişte başarılı; kernel testi veya Polkit geçişi değil |
| Gerçek system-bus/Polkit ve Debian/Fedora | **Henüz doğrulanmadı** |

Sayısal-index hardening sonrası yeni helper/root test ikilisiyle standart gerçek root suite yeniden koşulmalı. Önceki 6/6'yı güncel dirty kodun kapsamlı geçişi diye sunma. Exit77, derleme başarısı veya izin hatası beklenen davranış RED'i yerine geçmez. Son test sayısını yeniden koşmadan artırıp “371 geçti” deme.

## 7. İzole VM ve tekrar üretme notları

Onaylı tek yeni VM: `routelane-test-u2404-20261014`; Ubuntu 24.04.5, kernel 6.8.0-142-generic, nft 1.0.9; 2 vCPU/2 GiB/12 GiB. Repo/home mount veya ek fiziksel bridged interface kullanılmadı. `slave-01`, `master-01`, `master-02`, `central-lab-01` kapsam dışı; dokunma.

Önceki oturum sonunda test namespace listesi boştu; host routing/DNS/sysctl/kurulu servisler değiştirilmedi. Bu dokümantasyon turunda VM durumu yeniden sorgulanmadı.

Ignored çalışma alanında VM scriptleri: `vm-baseline-run.sh`, `vm-capture-baseline.sh`, `vm-nft-roundtrip.py`; fixture'lar: `primary-policy.{json,nft}`, `expected-primary-policy.json`.

Guest çalışma dosyaları `/home/ubuntu/` altında: `routelane-root-baseline`, `routelane-helper-candidate`, dondurulmuş `routelane-helper-baseline`, `vm-baseline-run.sh`, `vm-nft-roundtrip.py`. Scriptin beklediği helper yolu ve CARGO_MANIFEST_DIR kaynak script yolu guest içinde oluşturulmuştu; gerçek yolları runner/kaynak koddan doğrula. Guest'e kopyalanan artifact'ler yeni çalışma ağacından eski olabilir; tarih/hash kontrolü yap.

**Önemli build tuzağı:** `cargo test --all-targets`, `target/debug/routelane-helper` dosyasını root-integration özelliği olmayan binary ile değiştirebilir. Feature'lı helper'ı root tests ile seri olarak yeniden derle ve hemen guest'e aktar; taşınan artifact kimliğini doğrula. Test stdio yolu gerçek system-bus/Polkit yetkilendirme testi değildir; bypass'u üretime taşıma.

Frozen eski nft fixture: `tests/fixtures/nftables/legacy-primary-baseline.nft`, kaynak `254d69a`, SHA256 `f581c1775f73d2742a70bea46a68343a26e5bac0260eaf16db9e753203fbe2a3`.

## 8. Sıradaki uygulama adımları ve kabul sınırı

1. Yeni talep uygulamaya devam etmekse önce dirty diff'i/Task 6'yı oku, son test bloğunu rustfmt ile biçimlendir; baseline'ı koruduğunu kontrol et. Aşağıdaki odaklı testleri tekrar çalıştır.
2. Journal'ı explicit version'la; gerçek eski V1 `StoredAppliedState`/`KernelPlan` DTO ve legacy doğrulayıcıyı **cleanup-only** dondur. Eski state'e uydurma primary default ekleyip runtime yetkisi verme. Boyut limitlerini kontrollü güncelle.
3. Setting receipts'i durable pending/commit/rollback/cleanup'a bağla. Journal/fsync hatası sıfır ayar yazımı yapmalı; committed save hatası receipt kaybettirmemeli; kimlik/değer değişmişse yabancı ayarı geri yazma. Aynı-değer admin yazımı compare-and-restore ile ayırt edilemez; bu sınırı belgele.
4. Terminal unreachable route/rule komutlarını exact ownership/crash-prefix validator'larıyla **birlikte** bağla; planner builder var diye runtime'ı tamamlanmış sayma. Tam kimliği mutasyondan hemen önce yeniden doğrula.
5. Servis `ProtectKernelTunables=yes` kalsın; gerekiyorsa yalnız belgelenmiş arayüz src_valid_mark yazımını sağlayan dar exception. Gerçek systemd sandbox doğrulaması ayrıca gerekir.
6. Task 6 unit/contracts + standart/strict izole helper testleri GREEN olmadan Task 7'yi geçmiş veya Task 8 otomasyonunu etkin sayma.
7. Task 7: gerçek TCP, UDP request/reply, IPv6/no-family escape, strict/loose RPF, uzun yedek oturumunun failback sonrası devamı, source/address kaybı, yerel kontrol ve foreign sentinel cleanup kanıtları.
8. Task 8–10: bounded root runtime/olaylar ve grant; IPC/restart correlation; GTK primary/backup seçimi, onay ve gerçek effective durum. Helper planını root topology'den üret; daemon preview'ını etkin gerçek sanma.
9. Task 11–12: fault/restart/system-bus Polkit ve Ubuntu/Debian/Fedora install/upgrade/remove/sandbox/kernel/GTK kabul matrisi. Ürün ancak bütün release kapılarıyla tamamlanır.

### Açık güvenlik riskleri

- Link kaybında kernel owned route'u silebilir. Auto refresh yalnız **bilinen eksik route + taze loss/identity kanıtı + değişmemiş tam NFT + ek/değişmiş reserved kaynak yok** ise bunu açıklayabilir. Keyfi subset kabulü veya hazır lane'deki admin route silinmesini link kaybı sayma yok.
- Manual lane-ID değişiklikleri slot→mark eşleşmesini değiştirebilir; eski conntrack/NAT kaynağı yeni lane'den kaçabilir. Gerçek kernel reproducer ve gerekirse dar **post-SNAT source+identity guard** gerekir. Mevcut pre-SNAT guard bunu kanıtlamaz. Global CT flush veya varsayımsal session survival vaat etme.
- Root runtime derleyicisi topology'yi dondurulmuş grant kimlikleriyle filtrelemeli; yalnız `PrimarySelector` kontrolü, planner'ın onaysız yeniden kullanılan cihazı görmesini engellemez.
- Modern guard var/journal yok durumunun otomatik recovery yolu henüz güvenli kanıtlanmadı; adında routelane geçiyor diye temizleme yok.
- Sayısal interface adının nft dump ABI belirsizliğini normalize ederek gizleme; fail-closed kal.

## Suggested Skills

- `superpowers:using-superpowers`: başlangıçta ilgili yönergeleri yükle; kullanıcı kapsamı ve no-agent tercihi öncelikli.
- `matt-skills-curated:implement` veya `superpowers:executing-plans`: onaylı planın Task 6 sınırını uygula.
- `superpowers:test-driven-development`: yeni journal/legacy/rollback davranışında önce gerçek RED assertion.
- `superpowers:systematic-debugging`: strict-RPF ve kernel ABI sorunlarında kanıt→hipotez→dar test.
- `superpowers:verification-before-completion`: geçmiş sonucu yeni başarı diye sunma; gerçek komut çıktısını doğrula.
- `matt-skills-curated:handoff`: oturum sonunda yeni durum ve bir sonraki adımı aktar.

## 9. Tam devam komutları

Depo kökünde **ilk komut**:

```bash
rtk git status --short --branch
```

Sonra yalnız okuma/odaklı rootless kontrol:

```bash
rtk git diff -- src/backend/privileged.rs src/backend/interface_settings.rs
rtk proxy sed -n '236,269p' docs/superpowers/plans/2026-10-14-primary-connection-failover.md
rtk cargo test --test primary_transaction_contract
rtk cargo test --lib pending_commit_failure_restores_exact_previous_state
rtk proxy cargo fmt --all -- --check
```

`git diff` untracked dosyanın içeriğini göstermez; `interface_settings.rs` için ayrıca `rtk proxy sed -n '1,300p' src/backend/interface_settings.rs` kullan. Şu an fmt kontrolünün yukarıdaki test bloğunda başarısız olması beklenir; belge isteği bunu düzeltme yetkisi değildir.

Uygulamaya devam talebi geldikten sonra değişikliği tamamla; `rtk cargo test --test transaction_contract`, `rtk cargo test --lib backend::privileged`, `rtk cargo test --all-targets`, `rtk cargo clippy --all-targets -- -D warnings` ve fmt gate'ini çalıştır. Kernel testlerini yalnız onaylı guest içinde root olarak `bash scripts/run-root-integration.sh` ile veya doğrulanmış prebuilt guest runner üzerinden çalıştır; workstation'da sudo ile başlatma.

Yeni geliştiriciye verilebilecek başlangıç istemi:

> Bu handoff'u, AGENTS.md'yi ve ana bağlantı/failover spec/planını oku. Kullanıcıya ait dirty baseline'ı koru. Özellik tamamlanmış değil: Task 6 journal/legacy cleanup/receipt/terminal ownership entegrasyonundan devam et. Rootless ve gerçek izole kernel kanıtını ayır; host ağına/kurulumuna dokunma. Ana dalda inline ve alt ajansız çalış. Önce durumu ve sıradaki dar RED testini bildir.
