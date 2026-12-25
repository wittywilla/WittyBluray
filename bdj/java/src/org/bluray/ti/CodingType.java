// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package org.bluray.ti;
/** How a stream of a title is coded. */
public class CodingType {
    private final String name;
    public static final CodingType MPEG2_VIDEO = new CodingType("MPEG2_VIDEO");
    public static final CodingType MPEG4_AVC_VIDEO = new CodingType("MPEG4_AVC_VIDEO");
    public static final CodingType SMPTE_VC1_VIDEO = new CodingType("SMPTE_VC1_VIDEO");
    public static final CodingType LPCM_AUDIO = new CodingType("LPCM_AUDIO");
    public static final CodingType DOLBY_AC3_AUDIO = new CodingType("DOLBY_AC3_AUDIO");
    public static final CodingType DTS_AUDIO = new CodingType("DTS_AUDIO");
    public static final CodingType DOLBY_LOSSLESS_AUDIO = new CodingType("DOLBY_LOSSLESS_AUDIO");
    public static final CodingType DOLBY_DIGITAL_PLUS_AUDIO = new CodingType("DOLBY_DIGITAL_PLUS_AUDIO");
    public static final CodingType DTS_HD_AUDIO = new CodingType("DTS_HD_AUDIO");
    public static final CodingType DTS_HD_AUDIO_EXCEPT_XLL = new CodingType("DTS_HD_AUDIO_EXCEPT_XLL");
    public static final CodingType DTS_HD_AUDIO_XLL = new CodingType("DTS_HD_AUDIO_XLL");
    public static final CodingType DTS_HD_AUDIO_LBR = new CodingType("DTS_HD_AUDIO_LBR");
    public static final CodingType DOLBY_DIGITAL_PLUS_AUDIO_SECONDARY = new CodingType("DOLBY_DIGITAL_PLUS_AUDIO_SECONDARY");
    public static final CodingType DTS_HD_AUDIO_SECONDARY = new CodingType("DTS_HD_AUDIO_SECONDARY");
    public static final CodingType PRESENTATION_GRAPHICS = new CodingType("PRESENTATION_GRAPHICS");
    public static final CodingType INTERACTIVE_GRAPHICS = new CodingType("INTERACTIVE_GRAPHICS");
    public static final CodingType TEXT_SUBTITLE = new CodingType("TEXT_SUBTITLE");
    protected CodingType(String name) { this.name = name; }
    public String toString() { return name; }
}
