#include <libraw/libraw.h>

#include <cmath>
#include <cstdio>
#include <cstring>
#include <iomanip>
#include <iostream>
#include <string>

namespace {

bool valid_positive3(const float values[4]) {
  for (int i = 0; i < 3; ++i) {
    if (!std::isfinite(values[i]) || values[i] <= 0.0f) return false;
  }
  return true;
}

template <size_t N>
void print_vector(const char* label, const float (&values)[N]) {
  std::cout << label << "=";
  for (size_t i = 0; i < N; ++i) {
    if (i) std::cout << ",";
    if (std::isfinite(values[i])) std::cout << values[i];
    else std::cout << "non_finite";
  }
  std::cout << "\n";
}

template <size_t R, size_t C>
void print_matrix(const char* label, const float (&values)[R][C]) {
  std::cout << label << "=";
  bool first = true;
  for (size_t r = 0; r < R; ++r) {
    for (size_t c = 0; c < C; ++c) {
      if (!first) std::cout << ",";
      first = false;
      if (std::isfinite(values[r][c])) std::cout << values[r][c];
      else std::cout << "non_finite";
    }
  }
  std::cout << "\n";
}

template <size_t R, size_t C>
bool matrix_nonzero(const float (&values)[R][C]) {
  for (size_t r = 0; r < R; ++r) {
    for (size_t c = 0; c < C; ++c) {
      if (std::isfinite(values[r][c]) && std::fabs(values[r][c]) > 1e-8f) {
        return true;
      }
    }
  }
  return false;
}

void print_matrix_health(const char* label, bool nonzero) {
  std::cout << label << "_NONZERO=" << (nonzero ? "true" : "false") << "\n";
}

std::string clean_value(const char* value) {
  std::string result = value ? value : "";
  for (char& ch : result) {
    if (ch == '\n' || ch == '\r' || ch == '=') ch = '_';
  }
  return result;
}

void audit_file(const char* path, int& failures) {
  LibRaw raw;
  const int open_status = raw.open_file(path);
  std::cout << "\n===== FILE " << path << " =====\n";
  std::cout << "LIBRAW_VERSION=" << LibRaw::version() << "\n";
  std::cout << "OPEN_STATUS=" << open_status << "\n";
  if (open_status != LIBRAW_SUCCESS) {
    std::cout << "OPEN_ERROR=" << LibRaw::strerror(open_status) << "\n";
    ++failures;
    return;
  }

  const int unpack_status = raw.unpack();
  std::cout << "UNPACK_STATUS=" << unpack_status << "\n";
  if (unpack_status != LIBRAW_SUCCESS) {
    std::cout << "UNPACK_ERROR=" << LibRaw::strerror(unpack_status) << "\n";
    ++failures;
    raw.recycle();
    return;
  }

  const libraw_data_t& data = raw.imgdata;
  const libraw_iparams_t& id = data.idata;
  const libraw_image_sizes_t& size = data.sizes;
  const libraw_colordata_t& color = data.color;

  std::cout << "MAKE=" << clean_value(id.make) << "\n";
  std::cout << "MODEL=" << clean_value(id.model) << "\n";
  std::cout << "NORMALIZED_MAKE=" << clean_value(id.normalized_make) << "\n";
  std::cout << "NORMALIZED_MODEL=" << clean_value(id.normalized_model) << "\n";
  std::cout << "UNPACK_FUNCTION=" << clean_value(raw.unpack_function_name()) << "\n";
  std::cout << "COLORS=" << id.colors << "\n";
  std::cout << "FILTERS=" << id.filters << "\n";
  std::cout << "COLOR_DESCRIPTION=" << clean_value(id.cdesc) << "\n";
  std::cout << "RAW_WIDTH=" << size.raw_width << "\n";
  std::cout << "RAW_HEIGHT=" << size.raw_height << "\n";
  std::cout << "IMAGE_WIDTH=" << size.width << "\n";
  std::cout << "IMAGE_HEIGHT=" << size.height << "\n";
  std::cout << "TOP_MARGIN=" << size.top_margin << "\n";
  std::cout << "LEFT_MARGIN=" << size.left_margin << "\n";
  std::cout << "FLIP=" << size.flip << "\n";
  std::cout << "RAW_BITS=" << color.raw_bps << "\n";
  std::cout << "BLACK=" << color.black << "\n";
  std::cout << "DATA_MAXIMUM=" << color.data_maximum << "\n";
  std::cout << "MAXIMUM=" << color.maximum << "\n";
  std::cout << "LINEAR_MAX=" << color.linear_max[0] << "," << color.linear_max[1]
            << "," << color.linear_max[2] << "," << color.linear_max[3] << "\n";
  std::cout << "CBLACK=";
  for (int i = 0; i < 16; ++i) {
    if (i) std::cout << ",";
    std::cout << color.cblack[i];
  }
  std::cout << "\n";
  std::cout << "DNG_VERSION=" << id.dng_version << "\n";
  std::cout << "AS_SHOT_WB_ALREADY_APPLIED=" << data.color.as_shot_wb_applied << "\n";

  print_vector("CAM_MUL_RGBE", color.cam_mul);
  print_vector("PRE_MUL_RGBE", color.pre_mul);
  std::cout << "CAM_MUL_RGB_VALID=" << (valid_positive3(color.cam_mul) ? "true" : "false") << "\n";
  std::cout << "PRE_MUL_RGB_VALID=" << (valid_positive3(color.pre_mul) ? "true" : "false") << "\n";
  print_matrix("CAM_XYZ_4X3", color.cam_xyz);
  print_matrix("RGB_CAM_3X4", color.rgb_cam);
  print_matrix("CMATRIX_3X4", color.cmatrix);
  print_matrix("CCM_3X4", color.ccm);
  print_matrix_health("CAM_XYZ", matrix_nonzero(color.cam_xyz));
  print_matrix_health("RGB_CAM", matrix_nonzero(color.rgb_cam));
  print_matrix_health("CMATRIX", matrix_nonzero(color.cmatrix));
  print_matrix_health("CCM", matrix_nonzero(color.ccm));

  for (int index = 0; index < 2; ++index) {
    std::cout << "DNG_COLOR_" << index << "_ILLUMINANT=" << data.color.dng_color[index].illuminant << "\n";
    print_matrix(index == 0 ? "DNG_COLOR_0_COLOR_MATRIX_4X3" : "DNG_COLOR_1_COLOR_MATRIX_4X3",
                 data.color.dng_color[index].colormatrix);
  }

  std::cout << "DEFAULT_CROP=" << data.color.dng_levels.default_crop[0] << ","
            << data.color.dng_levels.default_crop[1] << ","
            << data.color.dng_levels.default_crop[2] << ","
            << data.color.dng_levels.default_crop[3] << "\n";
  std::cout << "DNG_AS_SHOT_NEUTRAL=";
  for (int i = 0; i < 4; ++i) {
    if (i) std::cout << ",";
    std::cout << data.color.dng_levels.asshotneutral[i];
  }
  std::cout << "\n";

  std::cout << "MASK_RECTS=";
  bool first_mask = true;
  for (int i = 0; i < 8; ++i) {
    for (int j = 0; j < 4; ++j) {
      const int value = size.mask[i][j];
      if (value != 0) {
        if (!first_mask) std::cout << ";";
        first_mask = false;
        std::cout << i << ":" << j << ":" << value;
      }
    }
  }
  std::cout << "\n";

  std::cout << "CFA_4X4=";
  for (int row = 0; row < 4; ++row) {
    for (int col = 0; col < 4; ++col) {
      if (row || col) std::cout << ",";
      const int channel = raw.COLOR(row, col);
      if (channel >= 0 && channel < 4 && id.cdesc[channel] != '\0') {
        std::cout << id.cdesc[channel];
      } else {
        std::cout << channel;
      }
    }
  }
  std::cout << "\n";
  const bool raw_buffer_present =
      data.rawdata.raw_image || data.rawdata.color4_image ||
      data.rawdata.color3_image || data.rawdata.float_image ||
      data.rawdata.float3_image || data.rawdata.float4_image;
  std::cout << "DECODED_RAW_BUFFER_PRESENT="
            << (raw_buffer_present ? "true" : "false") << "\n";
  std::cout << "POSTPROCESSING_CALLED=false\n";
  raw.recycle();
}

} // namespace

int main(int argc, char** argv) {
  std::cout << std::setprecision(9);
  if (argc < 2) {
    std::cerr << "usage: libraw-camera-audit <raw-file> [raw-file ...]\n";
    return 2;
  }
  int failures = 0;
  for (int i = 1; i < argc; ++i) audit_file(argv[i], failures);
  std::cout << "\nAUDIT_FILE_COUNT=" << (argc - 1) << "\n";
  std::cout << "AUDIT_DECODE_FAILURES=" << failures << "\n";
  return failures == 0 ? 0 : 1;
}
