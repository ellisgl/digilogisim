// Their memory-map compiler (map_generator.html), with the browser parts
// replaced by a command line: node regen.js <source> <out.bin>.
function log() {}
function markError() {}
function getEntropy() { return -1; }
function evaluateExpressions(rawText) {  // text parsing & memory map generating function
    const util = {  // structure that will be a bridge between code written by user and this function (evaluateExpressions)
        dataBusVal: 0,
        addressBusVal: 0,
        wasDataKnown: 0,
        isDataBusKnown: [],
        addressBus,
        getDataBus,
        setDataBus
    };

    let memContents = new Uint8Array(2137).fill(69);  // initial memory map buffer

    let parseResult = insertFunctions(rawText);  // replace A[...] and D[...] with addressBus(), getDataBus() and setDataBus()
    if(parseResult.message != "") {  // an error occurred
        return {binary: memContents, message: parseResult.message};
    }
    
    if(parseResult.widthA == 0) {
        return {binary: memContents, message: "address bus usage not specified."};
    }
    if(parseResult.widthD == 0) {
        return {binary: memContents, message: "data bus usage not specified."};
    }
    
    let addresses = Math.pow(2, parseResult.widthA);  // required memory addresses
    let logString = "";
    if(parseResult.widthA > 24) {  // 16M addresses exceeded
        logString += `Warning: excessive address bus width (${parseResult.widthA}), limited to 24.\n`;
        addresses = Math.pow(2, 24);
    }
    if(parseResult.widthD > 16) {  // too wide data bus
        logString += `Warning: excessive data bus width (${parseResult.widthD}), limited to 16.\n`;
    }
    
    let parsedText = parseResult.processed;  // user code with inserted functions
    let processInput;
    try {
        processInput = new Function(`{${Object.keys(util).join(", ")}}`, parsedText);  // create a function from user code
    }
    catch(err) {  // failed to create function handler
        console.log(err);
        return {binary: memContents, message: err.message};
    }
    
    let startLine = getLineOffset(parsedText, processInput);  // line at which user code starts inside generated function
    let data16mode = (parseResult.widthD > 8);  // 16-bit data bus mode
    let memBytes = data16mode ? addresses * 2 : addresses;  // required memory bytes
    memContents = new Uint8Array(memBytes).fill(0xFF);  // memory map buffer
    
    for(util.addressBusVal=0; util.addressBusVal<addresses; util.addressBusVal++) {  // loop through all possible addresses
        util.dataBusVal = 0;  // initial data bus value
        util.isDataBusKnown = new Array(16).fill(false);  // flags telling whether data was assigned to particular data bus line
        for(let j=0; j<16; j++) {   // loop trying to determine expression values that were dependent on not yet evaluated expressions
            util.wasDataKnown = true;
            
            try {
                processInput(util);  // call user code
            }
            catch(err) {  // execution failed
                markError(err.stack, rawText, startLine);
                return {binary: memContents, message: err.message};
            }
            
            if(util.wasDataKnown) {  // check whether all referenced data was known during execution
                break;
            }
            if(j == 15) {  // failed to determine some value(s), most likely caused by referencing a value of unassinged data bus line
                return {binary: memContents, message: "unable to determine expression value."};
            }
            /*  in case there is something like "D[1] = D[0]; D[0] = A[0]", D[0] is unknown during first iteration, and operation "D[1] = D[0];"
                results in util.wasDataKnown flag reset. D[0] is known after executing "D[0] = A[0]", and only after that D[1] can be set to value
                of D[0], so second iteration with the same address is needed. Such iterative approach works for simple case like the one above,
                but might fail with more complex ones while there is no indication of undetermined data. So value assignment after value reference
                is not recommended. It produces errors in most programming languages anyways.
            */
        }
        if(data16mode) {  // 16-bit data bus, little-endian order
            memContents[util.addressBusVal * 2] = util.dataBusVal & 0xFF;
            memContents[util.addressBusVal * 2 + 1] = util.dataBusVal >> 8;
            continue;
        }
        memContents[util.addressBusVal] = util.dataBusVal;  // 8-bit data bus
    }
    logString += `Target data bus width: ${data16mode ? "16-bit" : "8-bit"}\n`;
    logString += `Used memory space: ${formatSize(memBytes)}\n`;
    const entropy = getEntropy(memContents);  // estimate created logic complexity by calculating its entropy
    if(entropy == -1) {  // getEntropy function failed
        logString += "Could not estimate resource usage, check internet connection\n";
    }
    else {
        logString += `Estimated logic resources usage: ${entropy.toPrecision(3).substr(0, 4)}%\n`;
    }
    logString += "Success!";
    log(logString);
    return {binary: memContents, message: ""};
    
    function addressBus(bitSelect) {  // get value of selected address bus slice
        clampValues(bitSelect, 23);
        return sliceValue(bitSelect, util.addressBusVal);
    }
    
    function getDataBus(bitSelect) {  // get value of selected data bus slice
        clampValues(bitSelect, 15);
        for(let sel of bitSelect) {
            if(!util.isDataBusKnown[sel]) {  // attempt to get value of not yet assigned data bus line, reset util.wasDataKnown flag
                //console.log("Reference to line", sel);
                util.wasDataKnown = false;
                return NaN;
            }
        }
        return sliceValue(bitSelect, util.dataBusVal);
    }
    
    function setDataBus(bitSelect, busVal) {  // write value into selected data bus slice
        if(isNaN(busVal)) {  // attempt to write undetermined value into the data bus, reset util.wasDataKnown flag
            util.wasDataKnown = false;
            //console.log("writing value", busVal);
            return;
        }
        clampValues(bitSelect, 15);
        for(let sel of bitSelect) {
            util.isDataBusKnown[sel] = true;
        }
        util.dataBusVal = writeSlice(bitSelect, busVal, util.dataBusVal);
    }
    
    function clampValues(bitSelect, limit) {  // clamp input values & round them
        for(let i=0; i<bitSelect.length; i++) {
            bitSelect[i] = Math.round(Math.max(Math.min(bitSelect[i], limit), 0));
        }
    }
    
    function formatSize(byteSize) {  // file size string formatter
        const suffixes = ["B", "KB", "MB"];
        for(let i=2; i>=0; i--) {
            let divided = Math.floor(byteSize / Math.pow(2, i * 10));
            if(divided > 0) {
                return divided + suffixes[i];
            }
        }
        return "0B";
    }
}

function sliceValue(bitSelect, fullValue) {  // form a value from selected bits in a provided value
    let sliced = 0;
    for(let sel of bitSelect) {
        sliced <<= 1;
        sliced |= (fullValue >> sel) & 1;
    }
    return sliced;
}

function writeSlice(bitSelect, toWrite, originalVal) {  // write a value into selected bits in a provided value
    let bitAt = bitSelect.length - 1;
    for(let sel of bitSelect) {
        originalVal &= ~(1 << sel);
        originalVal |= ((toWrite >> bitAt--) & 1) << sel;
    }
    return originalVal;
}

function insertFunctions(rawText) {  // process raw user code
    const lineRanges = [/(?:(?<=\[))\s*(\d+)\s*:\s*(\d+)\s*(?:(?=\]))/g, /(\d+):(\d+)/g];  // [(sp)[number](sp):(sp)[number](sp)], [number]:[number]
    const addrLineList = /(?:(?<!\w)|^)A\[([^\]]+)\]/g;  // A[...]
    const dataLineListRead = /(?:(?<!\w)|^)D\[([^\]]+)\]/g;  // x = D[...]
    const dataLineListWrite = /(?:(?<!\w)|^)D\[([^\]]+)\]\s*=(?!=)\s*([^\;]*)/g;  // D[...] = x
    const general = /(?:(?<!\w)|^)[DA]\s*\[[^\]]*\]/g;  // D[...] / A[...]
    const original = rawText;
    let addressRange = 0;
    let dataRange = 0;
    
    for(let rangeType of lineRanges) {
        rawText = rawText.replace(rangeType, function(_, start, stop, assigned) {  // replace ranges with lists (eg. 3:0 -> 3, 2, 1, 0)
            start = Math.min(1000, Math.max(0, parseInt(start)));
            stop = Math.min(1000, Math.max(0, parseInt(stop)));
            let list = "";
            if(start <= stop) {
                for(let i=start; i<stop; i++) {
                    list += i + ", ";
                }
            }
            else {
                for(let i=start; i>stop; i--) {
                    list += i + ", ";
                }
            }
            list += stop;
            return list;
        });
    }
    
    rawText = rawText.replace(dataLineListWrite, function(_, list, assigned) {  // replace D[...] = x with setDataBus(..., x)
        updateDataRange(getList(list));
        return `setDataBus([${list}], ${assigned})`;
    });
    rawText = rawText.replace(dataLineListRead, function(_, list) {  // replace x = D[...] with x = getDataBus(...)
        updateDataRange(getList(list));
        return `getDataBus([${list}])`;
    });
    rawText = rawText.replace(addrLineList, function(_, list) {  // replace A[...] with addressBus(...)
        updateAddressRange(getList(list));
        return `addressBus([${list}])`;
    });
    
    let errMess = "";
    const matched = general.exec(rawText);
    if(matched) {  // some text matching D[...] / A[...] was not replaced and thus is invalid
        const lines = rawText.split("\n");
        const pos = matched.index;
        let lenSum = 0;
        let lineAt = 0;
        for(let line of lines) {
            lenSum += line.length + 1;
            if(lenSum > pos) {  // line with error reached
                break;
            }
            lineAt++;
        }
        markError("\n<anonymous>:" + lineAt, original, 0);  // mark invalid line
        errMess = "invalid syntax: " + matched[0];
    }
    
    //console.log(rawText);
    console.log("Top address line:", addressRange);
    console.log("Top data line:", dataRange);
    return {processed: rawText, widthA: addressRange, widthD: dataRange, message: errMess};
    
    function updateDataRange(indexList) {  // update data line count
        for(let i of indexList) {
            dataRange = Math.max(dataRange, i + 1);
        }
    }
    
    function updateAddressRange(indexList) {  // update address line count
        for(let i of indexList) {
            addressRange = Math.max(addressRange, i + 1);
        }
    }
    
    function getList(listString) {  // form an array from list string
        let raw = listString.split(",");
        for(let i=0; i<raw.length; i++) {
            const val = parseInt(raw[i]);
            raw[i] = Number.isInteger(val) ? val : -1;
        }
        return raw;
    }
}

function getLineOffset(inputExpr, genFunction) {  // get line at which user code starts in generated function
    let firstLine = (inputExpr.split("\n"))[0];
    let functionLines = genFunction.toString().split("\n");
    for(let i=0; i<functionLines.length; i++) {
        if(functionLines[i] == firstLine) {
            return i + 1;
        }
    }
    return -1;
}


const fs = require("fs");
const [src, out] = process.argv.slice(2);
const result = evaluateExpressions(fs.readFileSync(src, "utf8"));
if (result.message !== "") {
    console.error("error: " + result.message);
    process.exit(1);
}
fs.writeFileSync(out, Buffer.from(result.binary));
console.log(`${out}: ${result.binary.length} bytes`);
