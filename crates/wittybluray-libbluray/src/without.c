/* SPDX-License-Identifier: AGPL-3.0-or-later
 * Copyright (C) 2026 WittyWilla and contributors
 *
 * What libbluray's other files call in the parts that are left out of this build: decryption, Java
 * and disc images. Each says there is none, which is an answer libbluray already knows from a
 * computer without them. This program can therefore not load a decryption library or a Java.
 */

#include <string.h>

#include "bdj/bdj.h"
#include "disc/dec.h"
#include "disc/enc_info.h"
#include "disc/udf_fs.h"

BD_DEC *bdpriv_dec_init(struct dec_dev *dev, struct bd_enc_info *enc_info, const char *keyfile_path,
                        void *regs, void *psr_read, void *psr_write)
{
    (void)dev; (void)keyfile_path; (void)regs; (void)psr_read; (void)psr_write;
    memset(enc_info, 0, sizeof(*enc_info));
    return NULL;
}
void bdpriv_dec_close(BD_DEC **dec) { (void)dec; }
const uint8_t *bdpriv_dec_data(BD_DEC *dec, int type) { (void)dec; (void)type; return NULL; }
const uint8_t *bdpriv_dec_disc_id(BD_DEC *dec) { (void)dec; return NULL; }
void bdpriv_dec_start(BD_DEC *dec, uint32_t num_titles) { (void)dec; (void)num_titles; }
void bdpriv_dec_title(BD_DEC *dec, uint32_t title) { (void)dec; (void)title; }
void bdpriv_dec_application(BD_DEC *dec, uint32_t data) { (void)dec; (void)data; }
struct bd_file_s *bdpriv_dec_open_stream(BD_DEC *dec, struct bd_file_s *fp, uint32_t clip_id)
{
    (void)dec; (void)fp; (void)clip_id;
    return NULL;
}

BDJAVA *bdj_open(const char *path, struct bluray *bd, const char *bdj_disc_id, BDJ_CONFIG *storage)
{
    (void)path; (void)bd; (void)bdj_disc_id; (void)storage;
    return NULL;
}
void bdj_close(BDJAVA *bdjava) { (void)bdjava; }
int bdj_process_event(BDJAVA *bdjava, unsigned ev, unsigned param)
{
    (void)bdjava; (void)ev; (void)param;
    return -1;
}
int bdj_jvm_available(BDJ_CONFIG *storage) { (void)storage; return BDJ_CHECK_NO_JVM; }
/* Only bd_set_player_setting_str fills the settings, and nothing here calls it. */
void bdj_config_cleanup(BDJ_CONFIG *storage) { (void)storage; }

void *bdpriv_udf_image_open(const char *img_path, void *handle, int (*read_blocks)(void *, void *, int, int))
{
    (void)img_path; (void)handle; (void)read_blocks;
    return NULL;
}
void bdpriv_udf_image_close(void *udf) { (void)udf; }
const char *bdpriv_udf_volume_id(void *udf) { (void)udf; return NULL; }
struct bd_file_s *bdpriv_udf_file_open(void *udf, const char *filename) { (void)udf; (void)filename; return NULL; }
struct bd_dir_s *bdpriv_udf_dir_open(void *udf, const char *dirname) { (void)udf; (void)dirname; return NULL; }
