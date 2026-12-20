/* Abschnittsgrenzen für die Abdeckungszähler von libFuzzer unter Windows (MSVC-Linker).
 * Sonst liefert sie die ASan-Laufzeit von compiler-rt (sanitizer_coverage_win_sections.cpp);
 * die x64-Fassung fehlt in den Build Tools. Der Linker sortiert Abschnitte gleichen Namens nach
 * dem Teil hinter `$`: $A < $M (LLVM) < $Z. LLVM rechnet die 8 Byte des Startwerts heraus.
 * Die Endmarken sind 1 Byte groß: Eine 8-Byte-Marke erzwänge Füllbytes vor sich, dann passen
 * Zähler und PC-Tabelle nicht mehr zusammen. */
#include <stdint.h>

#pragma section(".SCOV$CA", read, write)
__declspec(allocate(".SCOV$CA")) uint64_t __start___sancov_cntrs = 0;
#pragma section(".SCOV$CZ", read, write)
__declspec(allocate(".SCOV$CZ")) unsigned char __stop___sancov_cntrs = 0;

#pragma section(".SCOVP$A", read)
__declspec(allocate(".SCOVP$A")) const uint64_t __start___sancov_pcs = 0;
#pragma section(".SCOVP$Z", read)
__declspec(allocate(".SCOVP$Z")) const unsigned char __stop___sancov_pcs = 0;
