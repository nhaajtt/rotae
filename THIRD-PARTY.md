# Third-party software

Rotae ships with:

| Component | Use | License |
|---|---|---|
| [PDFium](https://pdfium.googlesource.com/pdfium/) (`pdfium.dll`, build from [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)) | Reading and rendering PDFs | BSD-3-Clause / Apache-2.0 |
| [Tauri](https://tauri.app) and its plugins | App shell | MIT / Apache-2.0 |
| Rust crates listed in `src-tauri/Cargo.lock` | Image, PDF, archive, crypto and data handling | MIT / Apache-2.0 / BSD and similar |
| [Wix Madefor Display](https://fonts.google.com/specimen/Wix+Madefor+Display) (app, website, film) | Font | SIL Open Font License 1.1 |
| "Zenit-B Helios-44-2 2012 G1" by George Chernilevsky, Wikimedia Commons (website, film, README) | Photo, edited | Public domain |
| "Photography" by A. Brothers, 1892, page 41, Internet Archive (website) | Scan | Public domain |

Add-ons are **not** included in the installer. They are downloaded from their official
releases only when you press *Download* in Settings › Add-ons, and keep their own licenses:

| Add-on | Source | License |
|---|---|---|
| FFmpeg 9.1 ("essentials" build) | [GyanD/codexffmpeg](https://github.com/GyanD/codexffmpeg/releases/tag/9.1) | GPL-3.0 (this build) |
| whisper.cpp + `ggml-base` model | [ggml-org/whisper.cpp](https://github.com/ggml-org/whisper.cpp) | MIT |
| Real-ESRGAN ncnn Vulkan | [xinntao/Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN) | BSD-3-Clause |
| ONNX Runtime | [microsoft/onnxruntime](https://github.com/microsoft/onnxruntime) | MIT |
| IS-Net (background removal) | [danielgatis/rembg](https://github.com/danielgatis/rembg) | Apache-2.0 / model terms |
| YuNet 2023 March (face finding, 232,589 bytes) | [OpenCV Zoo](https://github.com/opencv/opencv_zoo/tree/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/face_detection_yunet) | MIT |
| PP-OCRv5 mobile text finding (4,826,518 bytes) | [PaddlePaddle/PP-OCRv5_mobile_det_onnx](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/tree/e6f4fa85f00e168c862bc462aebca69eef9b3d3d) | Apache-2.0 |
| PP-OCRv5 mobile Latin text reading (8,042,023 bytes) and its character list (in `src-tauri/resources/ocr/latin-dict.json`) | [PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx](https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx/tree/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f) | Apache-2.0 |
| EasyOCR `latin_g2` text reading, for Vietnamese (from the makers' weights `latin_g2.pth`, MD5 469869130aad1a34e8f9086f4262bc59, exported to ONNX with the LSTM weights in 8 bits; 8,058,733 bytes, built into the program as `src-tauri/resources/ocr/latin-g2-rec-int8.onnx`, character list `latin-g2-chars.json` from EasyOCR's `config.py`) | [JaidedAI/EasyOCR](https://github.com/JaidedAI/EasyOCR/releases/tag/v1.3) | Apache-2.0 |
| capa, FLOSS | [mandiant](https://github.com/mandiant) | Apache-2.0 |
| UPX | [upx/upx](https://github.com/upx/upx) | GPL-2.0+ with exception |
| qpdf | [qpdf/qpdf](https://github.com/qpdf/qpdf) | Apache-2.0 |
